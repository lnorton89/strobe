// ============================================================================
// Module:       strobe_app::session
// Description:  The one active scene: its controls, its compiled player, and
//               the per-frame step that feeds audio and controls into it.
//
// Dependencies: strobe-scene (SceneFolder, ControlBank); strobe-gfx
//               (ScenePlayer, Gl, Caps); crate::{audio, script}; the
//               scene's transitions (strobe_scene::transition)
// ============================================================================

//! The active scene.
//!
//! A [`Session`] is everything that exists while one scene plays. Loading
//! a new scene builds a whole new session and only then replaces the old
//! one, so a scene that fails to compile leaves the show running.
//!
//! ## Render resolution
//!
//! The scene renders at the output window's size times a *render scale*.
//! That scale is the main performance lever on an old laptop, because
//! fragment cost is proportional to pixel count: half scale is a quarter
//! of the work. [`render_size`] is the one place that arithmetic lives.
//!
//! ## Audio
//!
//! Audio is the app's, not the scene's: [`Session::advance`] takes the
//! [`AudioInput`] and asks it for the frame at the scene clock's time, so
//! the same capture (or synthetic track) carries on across scene changes.
//! The scalars go to the shaders as uniforms and the spectrum and
//! level-trail texels to the player's audio textures, before the passes
//! render.
//!
//! ## Scripts
//!
//! A scene with a `script.js` gets a [`ScriptRun`] built at load. The frame
//! order is fixed (see `docs/ARCHITECTURE.md`):
//!
//! ```text
//! clock -> audio frame -> script (events, update, control writes)
//!       -> ControlBank::tick -> audio textures -> script uniforms -> render
//! ```
//!
//! **Uniforms the script creates are compiled in at load, and only then.**
//! A shader cannot use a uniform nobody declared, and a show must not
//! compile shaders while it plays, so [`Session::load`] runs the script's
//! first frame *before* building the player and declares whatever it
//! published (in `setup()` or in that first `update`) in every pass
//! program, then seals the script's uniforms. That frame is part of the
//! scene's life, not a probe: it runs with the real audio at the scene's
//! start and a 60 Hz step, and the scene's second frame is its next. It
//! runs under the script's load budget, not a frame's (D324), since it is
//! paid while the scene loads.
//! A script that publishes a *new* uniform later (say, only once a beat is
//! heard) has that write refused with one console error; nothing is
//! recompiled (D161). A uniform whose name clashes with something the
//! scene declares is dropped with a warning.
//!
//! ## The scene clock
//!
//! `TIME` is the sum of the frames' `dt` since the scene (or its cue)
//! started. The sum is kept in `f64` and rounded to `f32` only for the
//! shader, the script and the audio (`SceneClock`, D391): an `f32` sum
//! four hours in rounds each frame's step to a whole number of its coarse
//! spacing, and the scene ran 45 s behind at 60 fps, 190 s at 144.
//!
//! The sealed uniforms are bound to the player's declared order once, at the
//! seal (D340), so a frame hands the player the script's values as they come,
//! with no lookup by name and no vector built.
//!
//! The previous frames' 64x36 downsample (`textureFinalPass`) comes from an
//! asynchronous pixel-buffer readback the player runs only when the script
//! mentions `textureFinalPass` (D162). It is a few frames old, and black
//! until the first one lands.

use crate::audio::AudioInput;
use crate::failures;
use crate::script::{self, ScriptRun, ScriptState};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use strobe_diag::failure;
use strobe_gfx::gl::Gl;
use strobe_gfx::slices::Pacer;
use strobe_gfx::{
    AudioTextures, Caps, FrameInputs, Handover, Mouse, Options, PendingPlayer, PlayerError,
    ScenePlayer,
};
use strobe_scene::assemble::ExtraType;
use strobe_scene::control::def::Values;
use strobe_scene::control::{ControlBank, ControlKind, Reaction, Signals};
use strobe_scene::preset::{self, Preset};
use strobe_scene::transition::Transitions;
use strobe_scene::{SceneError, SceneFolder};
use strobe_script::{ScriptInputs, ScriptUniform};

/// The script function whose mention turns the final-pass readback on.
const FINAL_PASS_CALL: &str = "textureFinalPass";

/// The step the script's load-time frame takes: one frame at 60 Hz.
const FIRST_FRAME_DT: f32 = 1.0 / 60.0;

/// The one frame a step of a paused scene takes (D1342): the nominal 60 Hz
/// frame, whatever the output's rate.
pub const STEP_DT: f32 = FIRST_FRAME_DT;

/// The next [`Session::id`].
static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The render scales the UI offers.
pub const RENDER_SCALE: RangeInclusive<f32> = 0.25..=1.0;

/// A scene's `TIME`: the frames' `dt` summed in `f64`, read as `f32`
/// (D391). Never wrapped, since shaders use `TIME` as a coordinate as often
/// as a phase (Q29). A playlist's show time, which the audio it hears is
/// evaluated at, is one too (D392).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SceneClock(f64);

impl SceneClock {
    /// A clock at `start` seconds.
    pub(crate) fn at(start: f32) -> Self {
        Self(f64::from(start))
    }

    /// Moves the clock on by `dt` seconds.
    pub(crate) fn advance(&mut self, dt: f32) {
        self.0 += f64::from(dt);
    }

    /// The time, as the shader and the script see it.
    pub(crate) fn seconds(self) -> f32 {
        self.0 as f32
    }
}

/// Smallest render target edge, so a minimised or tiny window still has a
/// valid framebuffer.
const MIN_EDGE: i32 = 16;

/// Clamps a requested scale into [`RENDER_SCALE`]; NaN becomes full scale.
pub fn clamp_scale(scale: f32) -> f32 {
    if scale.is_nan() {
        *RENDER_SCALE.end()
    } else {
        scale.clamp(*RENDER_SCALE.start(), *RENDER_SCALE.end())
    }
}

/// The render resolution for a `window` in pixels at `scale`, never larger
/// than `max_edge` (the context's texture limit).
pub fn render_size(window: [u32; 2], scale: f32, max_edge: i32) -> [i32; 2] {
    let scale = clamp_scale(scale);
    let edge = |pixels: u32| {
        let scaled = (pixels as f32 * scale).round() as i32;
        scaled.clamp(MIN_EDGE, max_edge.max(MIN_EDGE))
    };
    [edge(window[0]), edge(window[1])]
}

/// Why a scene could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The folder, `scene.json` or the controls were unreadable or invalid.
    #[error("{0}")]
    Scene(#[from] SceneError),
    /// A shader would not compile or link, or a GL resource was refused.
    /// Compiler messages already point at `main.glsl:N`.
    #[error("{0}")]
    Player(#[from] PlayerError),
}

/// Control targets by bank index, saved from one session to put back into
/// a fresh load of the same scene ([`Session::control_targets`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Targets {
    /// The scene's own controls.
    pub(crate) scene: Vec<(usize, Values)>,
    /// The meta controls.
    pub(crate) meta: Vec<(usize, Values)>,
    /// What the scene's controls react to (D1222); `None` in one saved
    /// before reactions, which leaves the scene's own alone.
    pub(crate) reactions: Option<Vec<(usize, Reaction)>>,
    /// The same for the meta controls.
    pub(crate) meta_reactions: Option<Vec<(usize, Reaction)>>,
    /// The palette the output was in, by name, `none` for none (D1272);
    /// `None` in one saved before palettes.
    pub(crate) palette: Option<String>,
    /// The scene's controls the operator has taken from a cue's recorded
    /// moves ([`crate::show::moves`], D1307).
    pub(crate) taken: Vec<usize>,
    /// The same for the meta controls.
    pub(crate) meta_taken: Vec<usize>,
}

/// Makes `bank` react as `saved` says, and to nothing else.
fn restore_reactions(bank: &mut ControlBank, saved: Option<&[(usize, Reaction)]>) {
    let Some(saved) = saved else { return };
    bank.clear_reactions();
    for (index, reaction) in saved {
        bank.set_reaction(*index, *reaction);
    }
}

/// Every reaction in `bank`, by control index.
fn reactions_of(bank: &ControlBank) -> Vec<(usize, Reaction)> {
    bank.reactions()
        .map(|(index, reaction)| (index, *reaction))
        .collect()
}

/// Every control's target in `bank`, by index; bangs hold no value.
fn targets_of(bank: &ControlBank) -> Vec<(usize, Values)> {
    bank.defs()
        .iter()
        .enumerate()
        .filter(|(_, def)| !matches!(def.kind, ControlKind::Bang(_)))
        .filter_map(|(index, _)| bank.target(index).map(|value| (index, *value)))
        .collect()
}

/// What the panels borrow from a session for one frame.
pub struct PanelParts<'a> {
    /// The scene's design title.
    pub title: &'a str,
    /// The scene's folder (library) name.
    pub name: &'a str,
    /// The scene's controls.
    pub controls: &'a mut ControlBank,
    /// The meta controls.
    pub meta: &'a mut ControlBank,
    /// The palette it asks for, by name.
    pub palette: Option<&'a str>,
    /// How the scene's script is doing, if it has one.
    pub script: Option<&'a ScriptState>,
    /// The scene's preset names.
    pub presets: &'a [String],
    /// The preset last recalled or saved.
    pub active_preset: Option<&'a str>,
    /// The player, for what `syn_Media` shows (D217).
    pub player: &'a ScenePlayer,
}

/// A seed for a scene's transitions, from the system clock, so two nights
/// do not change looks in the same order. Read once per load, never a
/// frame.
fn transition_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            since.as_secs() ^ (u64::from(since.subsec_nanos()) << 32)
        })
}

/// A scene's presets by name, and a line for each file that could not be read.
type ReadPresets = (Vec<(String, Preset)>, Vec<String>);

/// What a worker needs to prepare a scene's programs as well as read its
/// files: the dialect its text is assembled in and the program cache its
/// binaries are looked up in (G-15, D1122, D1131).
#[derive(Debug, Clone)]
pub struct Prepare {
    /// The context's dialect.
    pub dialect: strobe_scene::assemble::Dialect,
    /// The context's program cache, when it has one.
    pub cache: Option<strobe_gfx::progcache::ProgramCache>,
}

/// A scene's files read from disk and parsed, with its presets: everything
/// [`Session::begin`] needs from the disk, so a prerender can read it on a
/// worker while the frame thread keeps drawing (G-15, D1122). The frame
/// thread then calls [`Session::begin_read`], which touches no file.
#[derive(Debug)]
pub struct SceneRead {
    scene: SceneFolder,
    /// The scene's presets and what could not be read of them, when they
    /// were read with the files; `None` leaves [`Session::assemble`] to
    /// read them.
    presets: Option<ReadPresets>,
    /// What the read took, in milliseconds, for the load's log line.
    took_ms: f64,
    /// Every pass's fragment text, assembled on the worker too (D1123).
    fragments: Option<Vec<String>>,
    /// The dialect they were assembled in. A context that fell over to the
    /// other backend while the worker read is on another, and both are
    /// useless there (D1165).
    dialect: Option<strobe_scene::assemble::Dialect>,
    /// What the program cache held for each of them, looked up here (D1131).
    binaries: Option<Vec<strobe_gfx::progcache::Preread>>,
    /// Leave the programs' cache lookups to [`PendingSession::resolve`].
    deferred: bool,
}

impl SceneRead {
    /// Reads and validates the scene in `dir`, and with `presets` its
    /// presets too. With a `dialect`, the fragment text of every pass is
    /// assembled here as well (D1123). Reads files and builds text, and
    /// nothing else: any thread may call it.
    pub fn read(dir: &Path, presets: bool, prepare: Option<Prepare>) -> Result<Self, LoadError> {
        let t0 = std::time::Instant::now();
        crate::prerender::slow_disk(dir);
        let scene = SceneFolder::load(dir)?;
        let presets = presets.then(|| {
            // A preset saved a moment ago may still be on its way to the
            // folder (D1213). This thread can wait for it.
            crate::preset_writer::settle();
            preset::load_all(dir)
        });
        let read_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let fragments = prepare.as_ref().and_then(|prepare| {
            ScenePlayer::prepare_fragments(&scene, prepare.dialect, &Options::default())
        });
        let binaries = prepare
            .as_ref()
            .zip(fragments.as_ref())
            .and_then(|(prepare, texts)| {
                prepare
                    .cache
                    .as_ref()
                    .map(|cache| ScenePlayer::prepare_binaries(cache, prepare.dialect, texts))
            });
        Ok(Self {
            scene,
            presets,
            took_ms: read_ms,
            fragments,
            dialect: prepare.as_ref().map(|prepare| prepare.dialect),
            binaries,
            deferred: false,
        })
    }

    /// Leaves each program's cache lookup to [`PendingSession::resolve`], a
    /// few a frame, for a scene prepared behind a show (D1123).
    #[must_use]
    pub fn deferring(mut self) -> Self {
        self.deferred = true;
        self
    }
}

/// A scene being loaded, its shaders still with the driver (D555), from
/// [`Session::begin`]. Its script has started and run its first frame.
#[derive(Debug)]
pub struct PendingSession {
    name: String,
    dir: PathBuf,
    scene: SceneFolder,
    controls: ControlBank,
    meta: ControlBank,
    transitions: Transitions,
    script: Option<ScriptRun>,
    start: f32,
    player: PendingPlayer,
    /// Presets read ahead of the finish ([`SceneRead`]).
    presets: Option<ReadPresets>,
}

impl PendingSession {
    /// Whether the driver has finished every program, so
    /// [`Self::finish`] will not wait. Cheap enough for once a frame.
    pub fn ready(&self, gl: &Gl) -> bool {
        self.player.ready(gl)
    }

    /// Whether a program of it was new to this machine
    /// ([`PendingPlayer::made_new`]).
    pub fn made_new(&self) -> bool {
        self.player.made_new()
    }

    /// [`PendingPlayer::ready_to_draw`].
    pub fn ready_to_draw(&mut self, gl: &Gl, caps: &Caps, settle: strobe_gfx::Settle) -> bool {
        self.player.ready_to_draw(gl, caps, settle)
    }

    /// [`PendingPlayer::take_programs`].
    pub fn take_programs(
        &mut self,
        gl: &Gl,
        caps: &Caps,
        budget: std::time::Duration,
    ) -> Result<Option<std::time::Duration>, LoadError> {
        Ok(self.player.take_programs(gl, caps, budget)?)
    }

    /// [`PendingPlayer::build_time`].
    pub fn build_time(&self) -> Option<std::time::Duration> {
        self.player.build_time()
    }

    /// The scene's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the driver has gone too long without finishing one more of the
    /// programs, when a poll finds it not ready ([`PendingPlayer::overdue`]).
    pub fn overdue(&mut self, gl: &Gl) -> bool {
        self.player.overdue(gl)
    }

    /// Looks up and hands over the programs of a deferred begin
    /// ([`SceneRead::deferring`]), as many as fit `budget`; `true` when none
    /// is left (D1123).
    pub fn resolve(&mut self, gl: &Gl, budget: std::time::Duration) -> Result<bool, LoadError> {
        Ok(self.player.resolve(gl, Some(budget))?)
    }

    /// Sends the scene's pictures to the GPU, one frame's budget at a
    /// time; `true` once they are all up and [`Self::finish`] has nothing
    /// left to upload (G-10).
    pub fn stage_pictures(&mut self, gl: &Gl) -> bool {
        self.player
            .stage_pictures(gl, strobe_gfx::PICTURE_UPLOAD_BUDGET)
    }

    /// The scene's folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// [`PendingPlayer::probe_sizes`]: the scene's targets are one texel
    /// until it is shown (D1119).
    pub fn probe_sizes(&mut self) {
        self.player.probe_sizes();
    }

    /// Builds the player a step at a time, until `budget` is spent (at
    /// least one unit): `true` once [`Self::finish`] has only the rest of
    /// the session to assemble (D1117). The prerender calls it behind a
    /// playing scene so no frame waits for the whole build.
    pub fn advance(
        &mut self,
        gl: &Gl,
        caps: &Caps,
        budget: std::time::Duration,
    ) -> Result<bool, PlayerError> {
        self.player.advance(gl, caps, Some(budget))
    }

    /// [`Session::begin_view_players`] for a scene still with the driver, so
    /// its eyes compile beside its own shaders (D860).
    pub fn begin_view_players(
        &self,
        gl: &Gl,
        caps: &Caps,
        size: [i32; 2],
    ) -> Result<Option<Vec<PendingPlayer>>, LoadError> {
        begin_view_players(gl, caps, &self.scene, self.player.extras(), size)
    }

    /// Finishes the load, as [`Session::load`] does after its shaders:
    /// the player, the script's uniforms, presets and the startup preset.
    pub fn finish(self, gl: &Gl, caps: &Caps) -> Result<Session, LoadError> {
        Session::assemble(self, gl, caps)
    }
}

/// One loaded, compiled scene.
#[derive(Debug)]
pub struct Session {
    /// The scene's folder name.
    pub name: String,
    /// The scene's folder.
    pub dir: PathBuf,
    /// The scene's design title, from `scene.json`.
    pub title: String,
    /// Live control values; the UI writes targets here.
    pub controls: ControlBank,
    /// The meta controls (master, brightness, hue, mirror...). A script's
    /// `meta/` writes land here. The output post stage reads the picture
    /// controls from it (D180) and the audio path the gains (D184).
    pub meta: ControlBank,
    /// The palette the output is put into (D1270), by name; its colours are
    /// looked up before the post stage draws.
    pub palette: strobe_scene::palette::Choice,
    /// The compiled passes and render targets.
    pub player: ScenePlayer,
    /// The scene's preset names (`presets/<name>.json`), read once at load so
    /// that recalling one during a show touches no disk (D176).
    pub preset_names: Vec<String>,
    presets: Vec<Preset>,
    /// The preset last recalled or saved, for storing into a fav slot.
    pub active_preset: Option<String>,
    script: Option<ScriptRun>,
    /// The text of `script.js` when its script started, for
    /// [`Self::restart_script`].
    script_source: Option<String>,
    /// The `HARD_TRANSITIONS` and `SMOOTH_TRANSITIONS` uniforms (D489).
    transitions: Transitions,
    frame: u64,
    time: SceneClock,
    /// A number no other session in this process has, so a headset's eye
    /// players know when the scene they copy was replaced (D761).
    id: u64,
    /// The pointer and date this frame was rendered with, for
    /// [`Self::render_view`].
    last_mouse: Mouse,
    last_date: [f32; 4],
    /// The folder as it was read for this session, for a headset's eye
    /// players, so they match the bank and player they copy (D761).
    folder: SceneFolder,
    /// A Shadertoy import's `iTime`, summed in f64 (D701, I-08).
    import_clock: strobe_shadertoy::convert::ImportClock,
    /// An import's `iMouse` as Shadertoy keeps it, with the indexes of the
    /// Mouse pad and Click controls that can drive it (I-14). `None` for
    /// a scene without them, whose `_mouse` is the pointer as it is.
    import_mouse: Option<ImportMouse>,
    /// The pointer of the frame being drawn in slices, and the sound's
    /// values it began with ([`Session::advance_slices`]).
    sliced: Option<Mouse>,
    sliced_audio: Vec<f32>,
    /// Where the sound's values that reactions follow sit in a frame.
    signals: crate::react::SignalReader,
}

/// What a Shadertoy import needs to turn the pointer and its controls into
/// `iMouse` (I-14).
#[derive(Debug, Clone, Copy)]
struct ImportMouse {
    pad: usize,
    click: usize,
    state: crate::mouse::ShadertoyMouse,
}

impl Session {
    /// Reads, validates and compiles the scene in `dir`, rendering at
    /// `render_size`. The scene clock starts at `start` seconds.
    ///
    /// Shader errors already point at `main.glsl:N`; see
    /// [`crate::failures::scene_load`] for how an error is reported. A
    /// `script.js` that fails to start is reported and the scene loads
    /// without it.
    pub fn load(
        gl: &Gl,
        caps: &Caps,
        dir: &Path,
        name: &str,
        render_size: [i32; 2],
        start: f32,
        audio: &mut AudioInput,
    ) -> Result<Self, LoadError> {
        Self::begin(gl, caps, dir, name, render_size, start, audio)?.finish(gl, caps)
    }

    /// Starts loading the scene in `dir`: it is read, its script started,
    /// and its shaders handed to the driver without waiting for them
    /// (D555). On a driver that compiles in the background, poll
    /// [`PendingSession::ready`] once a frame and call
    /// [`PendingSession::finish`] when it says yes, so the output keeps
    /// drawing meanwhile. [`Self::load`] is `begin` then `finish`.
    pub fn begin(
        gl: &Gl,
        caps: &Caps,
        dir: &Path,
        name: &str,
        render_size: [i32; 2],
        start: f32,
        audio: &mut AudioInput,
    ) -> Result<PendingSession, LoadError> {
        let read = SceneRead::read(dir, false, None)?;
        Self::begin_read(gl, caps, read, dir, name, render_size, start, audio)
    }

    /// [`Self::begin`] for a scene already read ([`SceneRead::read`], on
    /// any thread): this does no file read of its own, so a frame that
    /// calls it pays for the script and the hand-over to the driver and
    /// not for the disk (G-15, D1122).
    #[expect(
        clippy::too_many_arguments,
        reason = "begin's arguments and the scene it already read"
    )]
    pub fn begin_read(
        gl: &Gl,
        caps: &Caps,
        read: SceneRead,
        dir: &Path,
        name: &str,
        render_size: [i32; 2],
        start: f32,
        audio: &mut AudioInput,
    ) -> Result<PendingSession, LoadError> {
        let t0 = std::time::Instant::now();
        let SceneRead {
            scene,
            presets,
            took_ms: read_ms,
            fragments,
            dialect,
            binaries,
            deferred,
        } = read;
        // Assembled again here, on this thread: once, for one scene.
        let (fragments, binaries) = if dialect == Some(caps.dialect) {
            (fragments, binaries)
        } else {
            (None, None)
        };
        let mut controls = ControlBank::new(scene.def.controls.clone())?;
        let mut meta = strobe_scene::meta::bank()?;
        let transitions = Transitions::new(&scene.def, transition_seed());

        let mut script = scene.script.as_deref().and_then(|source| {
            ScriptRun::start(source, name, &controls, &meta)
                .map_err(|error| failure::report(failures::script_load(name, &error)))
                .ok()
        });
        let started_ms = t0.elapsed().as_secs_f64() * 1000.0 + read_ms;
        // The script's first frame comes before the player, so the uniforms
        // it creates are known when the shaders are compiled.
        if let Some(run) = script.as_mut() {
            let frame = audio.frame_at(start);
            run.load_frame(
                FIRST_FRAME_DT,
                &ScriptInputs {
                    time: start,
                    frame_count: 0,
                    audio: &frame.scalars,
                    ..ScriptInputs::default()
                },
                &mut controls,
                &mut meta,
            );
        }
        let first_frame_ms = t0.elapsed().as_secs_f64() * 1000.0 + read_ms;
        let extras = script.as_ref().map_or_else(Vec::new, |run| {
            script::usable_extras(&scene.def, extras_of(run.uniforms()))
        });
        if !extras.is_empty() {
            log::info!("script uniforms compiled in at load: {}", names_of(&extras));
        }
        let player = ScenePlayer::begin_with(
            gl,
            caps,
            &scene,
            render_size,
            Options::default(),
            &extras,
            Handover {
                fragments,
                binaries,
                deferred,
            },
        )?;
        log::debug!(
            "{name}: begin: read {read_ms:.1} ms, script start {:.1} ms, script first frame {:.1} ms, shaders handed over {:.1} ms",
            started_ms - read_ms,
            first_frame_ms - started_ms,
            t0.elapsed().as_secs_f64() * 1000.0 + read_ms - first_frame_ms
        );
        Ok(PendingSession {
            name: name.to_string(),
            dir: dir.to_path_buf(),
            scene,
            controls,
            meta,
            transitions,
            script,
            start,
            player,
            presets,
        })
    }

    /// The rest of a load once the player is built.
    fn assemble(pending: PendingSession, gl: &Gl, caps: &Caps) -> Result<Self, LoadError> {
        let PendingSession {
            name,
            dir,
            scene,
            controls,
            meta,
            transitions,
            mut script,
            start,
            player,
            presets: read_presets,
        } = pending;
        let name = name.as_str();
        let dir = dir.as_path();
        let t0 = std::time::Instant::now();
        let mut player = player.finish(gl, caps)?;
        let player_ms = t0.elapsed().as_secs_f64() * 1000.0;
        // `textureFinalPass` costs a few blits and a fence a frame, so only
        // a script that names it pays for the readback (D162).
        if scene
            .script
            .as_deref()
            .is_some_and(|source| source.contains(FINAL_PASS_CALL))
        {
            player.enable_final_pass_readback()?;
        }
        // The shaders now hold every uniform the script may ever send. Their
        // names are resolved to the script's uniforms here, once, so a frame
        // looks none up (D340).
        if let Some(run) = script.as_mut() {
            run.seal_uniforms(player.extras().iter().map(|(name, _)| name.as_str()));
        }
        let script_source = script.as_ref().and(scene.script.clone());
        let mut session = Self {
            name: name.to_string(),
            dir: dir.to_path_buf(),
            title: scene.def.title.clone(),
            controls,
            meta,
            palette: strobe_scene::palette::Choice::default(),
            player,
            preset_names: Vec::new(),
            presets: Vec::new(),
            active_preset: None,
            script,
            script_source,
            transitions,
            frame: 0,
            time: SceneClock::at(start),
            id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            last_mouse: Mouse::default(),
            last_date: [0.0; 4],
            folder: scene,
            import_clock: strobe_shadertoy::convert::ImportClock::default(),
            import_mouse: None,
            sliced: None,
            sliced_audio: Vec::new(),
            signals: crate::react::SignalReader::new(),
        };
        session.import_mouse = session
            .controls
            .find(strobe_shadertoy::convert::MOUSE_PAD_CONTROL)
            .zip(
                session
                    .controls
                    .find(strobe_shadertoy::convert::MOUSE_CLICK_CONTROL),
            )
            .map(|(pad, click)| ImportMouse {
                pad,
                click,
                state: crate::mouse::ShadertoyMouse::default(),
            });
        session.send_script_uniforms();
        let uniforms_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let (presets, problems) = read_presets.unwrap_or_else(|| {
            crate::preset_writer::settle();
            preset::load_all(dir)
        });
        for problem in problems {
            log::warn!("{name}: preset: {problem}");
        }
        for (preset_name, loaded) in presets {
            session.preset_names.push(preset_name);
            session.presets.push(loaded);
        }
        let presets_ms = t0.elapsed().as_secs_f64() * 1000.0;
        session.apply_startup_preset();
        session.report_asset_problems();
        log::debug!(
            "{name}: assemble: player finish {player_ms:.1} ms, script uniforms {:.1} ms, presets read {:.1} ms, startup preset {:.1} ms",
            uniforms_ms - player_ms,
            presets_ms - uniforms_ms,
            t0.elapsed().as_secs_f64() * 1000.0 - presets_ms
        );
        Ok(session)
    }

    /// A new song started: the scene's hard transitions jump and its smooth
    /// families start crossfading to a new look (D489). Returns whether the
    /// scene has anything to change.
    pub fn song_change(&mut self) -> bool {
        if !self.transitions.can_change() {
            return false;
        }
        self.transitions.fire();
        log::info!("{}: a new look for the new song", self.name);
        true
    }

    /// Whether a new song changes how the scene looks: it has transitions
    /// with more than one value or member to choose from.
    pub fn has_transitions(&self) -> bool {
        self.transitions.can_change()
    }

    /// Whether the scene has a preset this name means.
    pub fn has_preset(&self, name: &str) -> bool {
        preset::find_name(&self.preset_names, name).is_some()
    }

    /// Writes preset `name` into the controls (and the meta controls, if the
    /// preset covers them) as targets. Returns what the preset held that
    /// this scene could not take. `Err` if there is no such preset.
    pub fn apply_preset(&mut self, name: &str) -> Result<Vec<String>, String> {
        let Some(index) = preset::find_name(&self.preset_names, name)
            .and_then(|found| self.preset_names.iter().position(|n| n == found))
        else {
            return Err(format!("the scene has no preset called \"{name}\""));
        };
        let Some(found) = self.presets.get(index) else {
            return Err(format!("the scene has no preset called \"{name}\""));
        };
        let problems = found.apply(&mut self.controls, &mut self.meta);
        if let Some(name) = found.palette_to_apply() {
            self.palette.set(Some(name));
        }
        self.active_preset = self.preset_names.get(index).cloned();
        Ok(problems)
    }

    /// The media preset `name` shows, when its media channel is on (D223).
    pub fn preset_media(&self, name: &str) -> Option<PathBuf> {
        let found = preset::find_name(&self.preset_names, name)?;
        let index = self.preset_names.iter().position(|n| n == found)?;
        self.presets.get(index)?.media_path(&self.dir)
    }

    /// The media the scene's startup preset ([`preset::startup`]) shows, if it
    /// has one with its media channel on.
    ///
    /// Applied at load with no question asked, so only media inside the
    /// scene folder counts: a scene folder's own `presets/default.json`
    /// naming `camera:`, a Spout or NDI source, an absolute path or a UNC
    /// path is ignored here (D910). The operator recalling the preset by
    /// hand, or choosing media, is still theirs to do.
    pub fn startup_media(&self) -> Option<PathBuf> {
        let found = preset::startup(&self.preset_names)?;
        let index = self.preset_names.iter().position(|n| n == found)?;
        let startup = self.presets.get(index)?;
        if startup.channels.media && !startup.media_is_folder_relative() {
            log::warn!(
                "{}: the default preset's media is not inside the scene folder, so it is not opened at load",
                self.name
            );
            return None;
        }
        startup.media_path(&self.dir)
    }

    /// Shows the media a scene is given when it is staged or goes live: the
    /// operator's (`operator`), else the default preset's, else the scene's
    /// own (D217, D223). Asking for what already shows starts nothing, so a
    /// staged scene that is taken keeps its picture (D1157).
    pub fn choose_media(&mut self, operator: Option<&Path>) {
        let media = operator
            .map(Path::to_path_buf)
            .or_else(|| self.startup_media());
        self.player
            .choose_media(media.map(strobe_gfx::MediaRequest::for_path));
    }

    /// Applies the scene's startup preset, if it has one: the look it starts
    /// with, the operator's `default` or what the scene came with
    /// ([`preset::startup`]).
    pub fn apply_startup_preset(&mut self) {
        if let Some(name) = preset::startup(&self.preset_names).cloned()
            && let Ok(problems) = self.apply_preset(&name)
        {
            for problem in problems {
                log::warn!("{}: {name} preset: {problem}", self.name);
            }
            self.active_preset = None;
        }
    }

    /// Puts the controls back to the look the scene starts with, for a fav
    /// slot that names the scene and no preset: the defaults, then the
    /// startup preset if the scene has one, as a load or a cue with no
    /// preset gives (D176). No preset is active afterwards, so a fav stored
    /// now stores none.
    pub fn reset_to_start(&mut self) {
        for index in 0..self.controls.defs().len() {
            self.controls.set_default(index);
        }
        self.controls.clear_reactions();
        self.apply_startup_preset();
        self.active_preset = None;
    }

    /// Captures the controls as preset `name`, remembers it in memory and
    /// returns it for the caller to write to disk.
    pub fn capture_preset(&mut self, name: &str) -> Preset {
        // What syn_Media shows goes in too, unless it is the scene's own
        // (D223).
        let media = (!self.player.media_is_scenes_own())
            .then(|| self.player.media_request().map(|r| r.path.clone()))
            .flatten();
        let captured = Preset::capture(
            name,
            &self.controls,
            &self.meta,
            preset::Channels::default(),
        )
        .with_palette(self.palette.name())
        .with_media(&self.dir, media.as_deref());
        match self
            .preset_names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(name))
        {
            Some(index) => {
                if let (Some(slot), Some(existing)) = (
                    self.presets.get_mut(index),
                    self.preset_names.get_mut(index),
                ) {
                    *slot = captured.clone();
                    *existing = name.to_string();
                }
            }
            None => {
                self.preset_names.push(name.to_string());
                self.presets.push(captured.clone());
            }
        }
        self.active_preset = Some(name.to_string());
        captured
    }

    /// Renames preset `from` to `to` in memory (after its file was renamed).
    pub fn rename_preset(&mut self, from: &str, to: &str) {
        if let Some(index) = self
            .preset_names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(from))
        {
            if let Some(name) = self.preset_names.get_mut(index) {
                *name = to.to_string();
            }
            if let Some(preset) = self.presets.get_mut(index) {
                preset.name = to.to_string();
            }
            if self
                .active_preset
                .as_deref()
                .is_some_and(|active| active.eq_ignore_ascii_case(from))
            {
                self.active_preset = Some(to.to_string());
            }
        }
    }

    /// Forgets preset `name` (after its file was deleted).
    pub fn forget_preset(&mut self, name: &str) {
        if let Some(index) = self
            .preset_names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(name))
        {
            self.preset_names.remove(index);
            self.presets.remove(index);
            if self
                .active_preset
                .as_deref()
                .is_some_and(|active| active.eq_ignore_ascii_case(name))
            {
                self.active_preset = None;
            }
        }
    }

    /// Reports, through the failure path, any cube map or media picture
    /// that did not load since the last call. The scene carries on without
    /// it (a black cube, a black `syn_Media`). A media picture decoding on
    /// its thread can fail well after load, which is why this also runs
    /// after each frame; with nothing to say it is one empty-vector swap.
    fn report_asset_problems(&mut self) {
        for problem in self.player.take_asset_problems() {
            failure::report(failures::asset_problem(&self.name, &self.dir, &problem));
        }
    }

    /// The scene clock, in seconds.
    pub fn time(&self) -> f32 {
        self.time.seconds()
    }

    /// Draws one frame (the scene is at its load size, tiny for a parked
    /// one) so the driver finishes any compilation it deferred to the first
    /// draw, then puts the clock back at `start`. A playlist does this to
    /// every scene while it loads, so no cue's first frame pays for it.
    pub fn prime(&mut self, audio: &mut AudioInput, start: f32) {
        self.advance(FIRST_FRAME_DT, audio, Mouse::default(), [0.0; 4]);
        self.restart_clock(start);
    }

    /// [`Self::prime`] for a scene prepared behind a show: one pixel per
    /// pass (D1097). Its buffers are not a picture afterwards, so the caller
    /// releases them (`player.release_targets()`) as every prerender does.
    pub fn prime_background(&mut self, audio: &mut AudioInput, start: f32) {
        self.advance_frame(FIRST_FRAME_DT, audio, Mouse::default(), [0.0; 4], true);
        self.restart_clock(start);
    }

    /// Whether the scene runs a script, whose state a skipped run-up would
    /// leave unbuilt.
    pub fn is_scripted(&self) -> bool {
        self.script_source.is_some()
    }

    /// Starts the scene clock and the frame count over at `start`, keeping
    /// what the passes have drawn. A playlist does this when a cue begins
    /// (D151): a scene that played an hour ago starts its next cue at its
    /// start, not at an hour.
    pub fn restart_clock(&mut self, start: f32) {
        self.time = SceneClock::at(start);
        self.frame = 0;
    }

    /// [`Self::restart_script`] at the scene's own time, for the operator's
    /// Restart script button (D911).
    pub fn restart_script_now(&mut self, audio: &mut AudioInput) {
        let start = self.time.seconds();
        self.restart_script(audio, start);
    }

    /// Starts the scene's script over, as loading the scene did: `script.js`
    /// is evaluated again, `setup()` runs, and the script's first frame runs
    /// at `start` with the audio there, so its control writes land before
    /// whatever the caller applies next. Its uniforms are sealed to the ones
    /// the shaders were compiled with, so nothing is compiled. A playlist
    /// does this when it cues the scene again (D323): a cue starts its scene
    /// from the beginning, script included. A script that no longer starts
    /// is reported and the scene carries on without it, as at load.
    pub fn restart_script(&mut self, audio: &mut AudioInput, start: f32) {
        let Some(source) = self.script_source.as_deref() else {
            return;
        };
        let mut run = match ScriptRun::start(source, &self.name, &self.controls, &self.meta) {
            Ok(run) => run,
            Err(error) => {
                failure::report(failures::script_load(&self.name, &error));
                self.script = None;
                return;
            }
        };
        let frame = audio.frame_at(start);
        run.load_frame(
            FIRST_FRAME_DT,
            &ScriptInputs {
                time: start,
                frame_count: 0,
                audio: &frame.scalars,
                ..ScriptInputs::default()
            },
            &mut self.controls,
            &mut self.meta,
        );
        run.seal_uniforms_to(self.player.extras().iter().map(|(name, _)| name.as_str()));
        self.script = Some(run);
        self.send_script_uniforms();
    }

    /// Takes a freshly loaded session to the moment `from`, the same scene
    /// before an edit, stopped at, and draws it there without stepping
    /// anything (D1343): the clock and an import's clock, the controls, the
    /// pointer and date. The script starts over at that time, as a reload
    /// starts it. `FRAMECOUNT` counts from 0 again, so a shader that fills
    /// its buffers on the first frame does, and the buffers hold no history.
    pub fn resume_moment(&mut self, from: &Session, audio: &mut AudioInput) {
        self.time = from.time;
        self.frame = 0;
        self.restart_script(audio, self.time.seconds());
        // After the script's load frame, whose writes the old values replace.
        self.controls.carry_all_from(&from.controls);
        self.meta.carry_all_from(&from.meta);
        self.import_clock = from.import_clock;
        self.last_mouse = from.last_mouse;
        self.last_date = from.last_date;
        let time = self.time.seconds();
        let audio = audio.frame_at(time);
        self.send_sound(audio);
        // At the time it was last stepped with no `dt`, so this moves nothing.
        let bass = audio.scalar("syn_BassLevel").unwrap_or(0.0);
        if let Some(rate) = strobe_shadertoy::convert::clock_rate(&self.controls, bass) {
            let itime = self.import_clock.step(time, 0.0, rate);
            self.player.set_import_clock(Some(itime as f32));
        }
        self.player
            .set_fill(strobe_scene::meta::MetaValues::read(&self.meta).fit_or_fill);
        self.player.set_date(self.last_date);
        self.player.set_sample_rate(audio.sample_rate);
        self.player.render(&FrameInputs {
            time,
            frame: 0,
            mouse: self.last_mouse,
            audio: &audio.scalars,
            controls: &self.controls,
            transitions: self.transitions.values(),
        });
        self.frame = 1;
        self.report_asset_problems();
    }

    /// The targets (what the operator last asked for) of the scene's
    /// controls and of the meta controls, for carrying across a rebuilt GL
    /// context, with what each reacts to. The meta ones matter most: a master faded to 0 must not come
    /// back at full brightness (D313). Bangs hold no value.
    pub fn control_targets(&self) -> Targets {
        Targets {
            scene: targets_of(&self.controls),
            meta: targets_of(&self.meta),
            reactions: Some(reactions_of(&self.controls)),
            meta_reactions: Some(reactions_of(&self.meta)),
            palette: Some(self.palette.saved().to_string()),
            ..Targets::default()
        }
    }

    /// Puts targets saved by [`Self::control_targets`] back.
    pub fn restore_control_targets(&mut self, targets: &Targets) {
        for (index, values) in &targets.scene {
            self.controls.set(*index, None, values);
        }
        for (index, values) in &targets.meta {
            self.meta.set(*index, None, values);
        }
        restore_reactions(&mut self.controls, targets.reactions.as_deref());
        restore_reactions(&mut self.meta, targets.meta_reactions.as_deref());
        if let Some(name) = targets.palette.as_deref() {
            self.palette.set(Some(name));
        }
    }

    /// The meta controls' values with the palette in force, as the output's
    /// post stage draws them.
    pub fn meta_values(&self) -> strobe_scene::meta::MetaValues {
        strobe_scene::meta::MetaValues::read(&self.meta).with_palette(self.palette.ramp())
    }

    /// What the controls panel shows and edits, borrowed together (the
    /// controls mutably, the rest not): the scene's title, its controls,
    /// and how its script is doing, if it has one.
    pub fn panel_parts(&mut self) -> PanelParts<'_> {
        PanelParts {
            title: self.title.as_str(),
            name: self.name.as_str(),
            controls: &mut self.controls,
            meta: &mut self.meta,
            palette: self.palette.name(),
            script: self.script.as_ref().map(ScriptRun::state),
            presets: &self.preset_names,
            active_preset: self.active_preset.as_deref(),
            player: &self.player,
        }
    }

    /// `mouse` with `_mouse` as an import's `iMouse` (I-14): Shadertoy's
    /// held position and click pulse, from the Click control when it is on
    /// (at the Mouse pad) and otherwise from a button held on the pointer.
    /// Any other scene gets the pointer as it is.
    fn import_pointer(&mut self, mouse: Mouse) -> Mouse {
        let [width, height] = self.player.render_size();
        let Some(import) = self.import_mouse.as_mut() else {
            return mouse;
        };
        let first = |index: usize, controls: &ControlBank, dimension: usize| {
            controls
                .output(index)
                .and_then(|values| values.get(dimension).copied())
                .unwrap_or(0.0)
        };
        let held = if first(import.click, &self.controls, 0) > 0.5 {
            Some([
                first(import.pad, &self.controls, 0).clamp(0.0, 1.0) * width as f32,
                first(import.pad, &self.controls, 1).clamp(0.0, 1.0) * height as f32,
            ])
        } else if mouse.click.iter().any(|held| *held > 0.5) {
            Some([mouse.mouse[0], mouse.mouse[1]])
        } else {
            None
        };
        Mouse {
            mouse: import.state.step(held),
            ..mouse
        }
    }

    /// Advances the scene by `dt` seconds and renders one frame into the
    /// player's output. `mouse` is the pointer over the output window and
    /// `date` is `strobe_Date` in local time (see [`crate::localtime`]).
    ///
    /// The script's `FRAMECOUNT` runs one ahead of the shader's, because
    /// its first frame already ran at load.
    pub fn advance(&mut self, dt: f32, audio: &mut AudioInput, mouse: Mouse, date: [f32; 4]) {
        self.advance_frame(dt, audio, mouse, date, false);
    }

    fn advance_frame(
        &mut self,
        dt: f32,
        audio: &mut AudioInput,
        mouse: Mouse,
        date: [f32; 4],
        probe: bool,
    ) {
        self.sliced = None;
        self.time.advance(dt);
        let moments = audio.moments();
        let audio = audio.frame_at(self.time.seconds());
        let mouse = self.step_frame(dt, audio, moments, mouse, date);
        self.send_sound(audio);
        let inputs = FrameInputs {
            time: self.time.seconds(),
            frame: self.frame,
            mouse,
            audio: &audio.scalars,
            controls: &self.controls,
            transitions: self.transitions.values(),
        };
        if probe {
            self.player.render_probe(&inputs);
        } else {
            self.player.render(&inputs);
        }
        self.frame += 1;
        self.report_asset_problems();
    }

    /// Draws on with one frame, as much of it as `pacer` grants this step
    /// ([`ScenePlayer::render_slices`]), and `true` once it is finished
    /// (D1177). The scene moves on by `dt` when a frame begins and not again
    /// until it is finished, so the frames are the ones [`Self::advance`]
    /// draws with the same `dt`s.
    pub fn advance_slices(
        &mut self,
        dt: f32,
        audio: &mut AudioInput,
        mouse: Mouse,
        date: [f32; 4],
        pacer: &mut Pacer,
    ) -> bool {
        if !self.player.mid_frame() || self.sliced.is_none() {
            self.time.advance(dt);
            let moments = audio.moments();
            let audio = audio.frame_at(self.time.seconds());
            let mouse = self.step_frame(dt, audio, moments, mouse, date);
            self.send_sound(audio);
            // Kept: the sound has moved on when the frame's last slice is
            // drawn.
            let mut scalars = std::mem::take(&mut self.sliced_audio);
            scalars.clear();
            scalars.extend_from_slice(&audio.scalars);
            self.sliced_audio = scalars;
            self.sliced = Some(mouse);
        }
        let inputs = FrameInputs {
            time: self.time.seconds(),
            frame: self.frame,
            mouse: self.sliced.unwrap_or_default(),
            audio: &self.sliced_audio,
            controls: &self.controls,
            transitions: self.transitions.values(),
        };
        if !self.player.render_slices(&inputs, pacer) {
            return false;
        }
        self.sliced = None;
        self.frame += 1;
        self.report_asset_problems();
        true
    }

    /// The sound as the textures the shaders read.
    fn send_sound(&mut self, audio: &strobe_audio::AudioFrame) {
        self.player.upload_audio(&AudioTextures {
            spectrum: &audio.spectrum,
            level_trail: &audio.level_trail,
            shadertoy: Some(&audio.shadertoy),
        });
    }

    /// Takes the scene through one frame of `dt` without drawing it: its
    /// clock, controls, transitions and script are then where
    /// [`Self::advance`] would have left them.
    /// For a scene whose picture has no past ([`Self::draws_history`]),
    /// the next frame drawn is the one it would have been (D1177).
    pub fn skip_frame(&mut self, dt: f32, audio: &mut AudioInput) {
        self.time.advance(dt);
        let moments = audio.moments();
        let audio = audio.frame_at(self.time.seconds());
        self.step_frame(dt, audio, moments, Mouse::default(), [0.0; 4]);
        self.frame += 1;
    }

    /// Whether a frame depends on the frames drawn before it:
    /// [`ScenePlayer::reads_history`], or a shader that says `discard`,
    /// which leaves what an earlier frame drew in that pixel.
    pub fn draws_history(&self) -> bool {
        self.player.reads_history()
            || std::iter::once(&self.folder.shader)
                .chain(&self.folder.pass_shaders)
                .any(|source| source_discards(source))
    }

    /// Moves everything but the clock and the picture on by `dt`: the script,
    /// the controls, and what the player is told of them. Returns the
    /// pointer as this scene takes it.
    fn step_frame(
        &mut self,
        dt: f32,
        audio: &strobe_audio::AudioFrame,
        moments: crate::react::Moments,
        mouse: Mouse,
        date: [f32; 4],
    ) -> Mouse {
        let mouse = self.import_pointer(mouse);
        let time = self.time.seconds();
        if let Some(run) = self.script.as_mut() {
            run.frame(
                dt,
                &ScriptInputs {
                    time,
                    frame_count: self.frame + 1,
                    audio: &audio.scalars,
                    mouse: mouse.mouse,
                    click: mouse.click,
                    muv: mouse.muv,
                    muvc: mouse.muvc,
                    final_pass: self.player.final_pass_pixels(),
                },
                &mut self.controls,
                &mut self.meta,
            );
            self.player.set_script_uniforms(run.values());
        }
        // What the controls that react hear (D1220); with none, nothing is
        // read.
        let signals = if self.controls.reacts() || self.meta.reacts() {
            self.signals.read(audio, moments)
        } else {
            Signals::SILENT
        };
        // A Shadertoy import's speed controls run at its clock's rate, so a
        // generated one follows st_speed as iTime does (D246); any other
        // scene ticks at 1. An exact-name lookup: no allocation a frame.
        let bass = audio.scalar("syn_BassLevel").unwrap_or(0.0);
        match strobe_shadertoy::convert::clock_rate(&self.controls, bass) {
            Some(rate) => {
                self.controls.tick_with(dt, rate, &signals);
                // An import's iTime, summed here in f64 (D701, I-08).
                let itime = self.import_clock.step(time, dt, rate);
                self.player.set_import_clock(Some(itime as f32));
            }
            None => self.controls.tick_with(dt, 1.0, &signals),
        }
        self.meta.tick_with(dt, 1.0, &signals);
        // Two meta controls act on the scene rather than the pixels: the
        // Transition button fires its song transitions (D489), and Fit or
        // Fill reaches `_ratioFix` (D578). Reading them allocates nothing.
        let scene_meta = strobe_scene::meta::MetaValues::read(&self.meta);
        if scene_meta.transition && self.transitions.can_change() {
            self.transitions.fire();
            log::info!(
                "{}: the Transition meta control fired a new look",
                self.name
            );
        }
        self.player.set_fill(scene_meta.fit_or_fill);
        self.transitions.step(dt);
        self.last_mouse = mouse;
        self.last_date = date;
        self.player.set_date(date);
        self.player.set_sample_rate(audio.sample_rate);
        mouse
    }

    /// A number no other session in this process has (D761).
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Starts building two more players of this scene at `size`, one per
    /// headset eye in VR's immersive mode (D761), declaring the same script
    /// uniforms; `None` when the scene never asks for the eye's rays, so it
    /// stays flat. See [`begin_view_players`].
    pub fn begin_view_players(
        &self,
        gl: &Gl,
        caps: &Caps,
        size: [i32; 2],
    ) -> Result<Option<Vec<PendingPlayer>>, LoadError> {
        begin_view_players(gl, caps, &self.folder, self.player.extras(), size)
    }

    /// Renders this frame again into `player`, one of the players
    /// [`Self::begin_view_players`] started, with the same clock, audio,
    /// controls, transitions, pointer, date and script values the scene's
    /// own player just had (D761). Advances nothing.
    pub fn render_view(&self, player: &mut ScenePlayer, audio: &mut AudioInput) {
        let time = self.time.seconds();
        let audio = audio.frame_at(time);
        if let Some(run) = self.script.as_ref() {
            player.set_script_uniforms(run.values());
        }
        player.set_date(self.last_date);
        player.upload_audio(&AudioTextures {
            spectrum: &audio.spectrum,
            level_trail: &audio.level_trail,
            shadertoy: Some(&audio.shadertoy),
        });
        player.render(&FrameInputs {
            time,
            frame: self.frame.saturating_sub(1),
            mouse: self.last_mouse,
            audio: &audio.scalars,
            controls: &self.controls,
            transitions: self.transitions.values(),
        });
    }

    /// Hands the script's uniform values to the player, in the order the
    /// player declared them. The script already holds them in that order
    /// (D340), so this is one copy into the player's buffer.
    fn send_script_uniforms(&mut self) {
        if let Some(run) = self.script.as_ref() {
            self.player.set_script_uniforms(run.values());
        }
    }
}

/// Whether `source`, its comments aside, says `discard`.
fn source_discards(source: &str) -> bool {
    use strobe_scene::glsl::{Kind, lex};
    lex(source).iter().any(|token| {
        // A macro's body is one token with its directive.
        (token.kind == Kind::Ident && token.text == "discard")
            || (token.kind == Kind::Directive && token.text.contains("discard"))
    })
}

/// Hands two copies of `scene` to the driver, one per headset eye (D761,
/// D860); nothing waits. `None` when no shader of the scene asks for the
/// eye's rays. The passes are built from `scene` as the session loaded
/// them, not as the disk has them now: the eyes must declare the same
/// controls and passes as the bank and player they are fed from. Both eyes
/// are started before either is read, so the driver builds them (and the
/// scene's own load) side by side where it can (D555).
fn begin_view_players(
    gl: &Gl,
    caps: &Caps,
    scene: &SceneFolder,
    extras: &[(String, ExtraType)],
    size: [i32; 2],
) -> Result<Option<Vec<PendingPlayer>>, LoadError> {
    let asks = std::iter::once(&scene.shader)
        .chain(&scene.pass_shaders)
        .any(|text| strobe_gfx::vr::asks_for_rays(text));
    if !asks {
        return Ok(None);
    }
    let mut eyes = Vec::with_capacity(2);
    for _ in 0..2 {
        eyes.push(ScenePlayer::begin(
            gl,
            caps,
            scene,
            size,
            Options::default(),
            extras,
        )?);
    }
    Ok(Some(eyes))
}

/// The `(name, type)` pairs of a script's uniforms, the shape the assembler
/// takes.
fn extras_of(uniforms: &[ScriptUniform]) -> Vec<(String, ExtraType)> {
    uniforms
        .iter()
        .map(|uniform| (uniform.name.to_string(), uniform.ty))
        .collect()
}

/// Names for a log line.
fn names_of(extras: &[(String, ExtraType)]) -> String {
    extras
        .iter()
        .map(|(name, ty)| format!("{name}: {}", ty.glsl()))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-slider scene in the temp directory, removed on drop.
    struct TempScene(PathBuf);

    impl Drop for TempScene {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The target of control `name`, first component.
    fn target(session: &Session, name: &str) -> Option<f32> {
        session
            .controls
            .find(name)
            .and_then(|index| session.controls.target(index))
            .map(|values| values[0])
    }

    /// A scene with a smoothed control and a buffer that brightens by 8/255
    /// a frame, so a frame that was drawn shows.
    fn feedback_scene(tag: &str) -> anyhow::Result<TempScene> {
        let dir = std::env::temp_dir().join(format!(
            "strobe-session-{tag}-{}.synScene",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir)?;
        let scene = TempScene(dir);
        std::fs::write(
            scene.0.join("scene.json"),
            r#"{ "CONTROLS": [ { "NAME": "level", "TYPE": "slider smooth", "DEFAULT": 0.0 } ],
                 "PASSES": [ { "TARGET": "trail", "WIDTH": "$WIDTH", "HEIGHT": "$HEIGHT" } ] }"#,
        )?;
        std::fs::write(
            scene.0.join("main.glsl"),
            "vec4 renderMain() {\n\
                 if (PASSINDEX == 0.0) return texture(trail, _uv) + vec4(8.0 / 255.0, 0.0, 0.0, 1.0);\n\
                 return vec4(texture(trail, _uv).r, fract(TIME * 7.0), level, 1.0);\n\
             }",
        )?;
        Ok(scene)
    }

    #[test]
    fn a_paused_scene_stands_still_and_a_step_moves_one_frame() -> anyhow::Result<()> {
        let scene = feedback_scene("pause")?;
        let headless = match strobe_gfx::Headless::new(strobe_gfx::Api::DesktopCore33) {
            Ok(headless) => headless,
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no headless context ({error})"));
                return Ok(());
            }
            Err(error) => return Err(anyhow::anyhow!("headless context required: {error}")),
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut audio = AudioInput::new(false);
        let mut session = Session::load(gl, &caps, &scene.0, "pause", [32, 32], 0.0, &mut audio)
            .map_err(|e| anyhow::anyhow!("load failed: {e}"))?;
        let mut pause = crate::pause::Pause::default();
        // What the app does each output frame.
        let frame =
            |pause: &mut crate::pause::Pause, session: &mut Session, audio: &mut AudioInput| {
                if let Some(dt) = pause.frame_dt(0.1) {
                    session.advance(dt, audio, Mouse::default(), [0.0; 4]);
                }
            };
        for _ in 0..4 {
            frame(&mut pause, &mut session, &mut audio);
        }
        pause.pause();
        let (time, count) = (session.time(), session.frame);
        let held = session.player.read_output();
        // A surfaceless context has no window to read back, so the two
        // presents are judged by the texture each one puts up.
        let presented = || {
            session.player.present([64, 48]);
            session.player.read_output()
        };
        let (first, second) = (presented(), presented());
        assert!(
            first.iter().any(|byte| *byte != 0),
            "a picture, so the comparison means something"
        );
        assert!(
            first == second,
            "two presents of a paused frame are the same"
        );
        for _ in 0..5 {
            frame(&mut pause, &mut session, &mut audio);
        }
        assert_eq!(session.time().to_bits(), time.to_bits(), "TIME stands");
        assert_eq!(session.frame, count, "FRAMECOUNT stands");
        assert!(
            session.player.read_output() == held,
            "and so do the picture and its buffer"
        );

        pause.step();
        frame(&mut pause, &mut session, &mut audio);
        frame(&mut pause, &mut session, &mut audio);
        assert_eq!(session.frame, count + 1, "one frame");
        assert!(
            (session.time() - time - STEP_DT).abs() < 1e-6,
            "of the nominal length, not the measured: {} after {time}",
            session.time()
        );
        let red = |pixels: &[u8]| i32::from(pixels.first().copied().unwrap_or(0));
        assert_eq!(
            red(&session.player.read_output()) - red(&held),
            8,
            "the buffer drew once"
        );
        Ok(())
    }

    #[test]
    fn a_paused_reload_draws_the_moment_it_stopped_at() -> anyhow::Result<()> {
        let scene = feedback_scene("reload")?;
        let headless = match strobe_gfx::Headless::new(strobe_gfx::Api::DesktopCore33) {
            Ok(headless) => headless,
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no headless context ({error})"));
                return Ok(());
            }
            Err(error) => return Err(anyhow::anyhow!("headless context required: {error}")),
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut audio = AudioInput::new(false);
        let load = |audio: &mut AudioInput| {
            Session::load(gl, &caps, &scene.0, "reload", [32, 32], 0.0, audio)
                .map_err(|e| anyhow::anyhow!("load failed: {e}"))
        };
        let mut before = load(&mut audio)?;
        let level = before
            .controls
            .find("level")
            .ok_or_else(|| anyhow::anyhow!("no level control"))?;
        before.controls.set(level, None, &[1.0]);
        for _ in 0..3 {
            before.advance(0.1, &mut audio, Mouse::default(), [0.0; 4]);
        }
        let mut after = load(&mut audio)?;
        after.resume_moment(&before, &mut audio);
        assert_eq!(
            after.time().to_bits(),
            before.time().to_bits(),
            "the same TIME"
        );
        assert_eq!(after.frame, 1, "one frame drawn, counted from 0");
        assert_eq!(
            after.controls.output(level),
            before.controls.output(level),
            "a control part way to its target is where it was"
        );
        let (was, now) = (before.player.read_output(), after.player.read_output());
        let pixel = |pixels: &[u8], channel: usize| pixels.get(channel).copied().unwrap_or(0);
        assert_eq!(
            (pixel(&now, 1), pixel(&now, 2)),
            (pixel(&was, 1), pixel(&was, 2)),
            "what comes from TIME and the control is as it was"
        );
        assert_eq!(pixel(&now, 0), 8, "the buffer starts over: no history");
        Ok(())
    }

    #[test]
    fn a_reset_to_the_start_is_the_default_preset_with_no_preset_active() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "strobe-session-start-{}.synScene",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir)?;
        let scene = TempScene(dir);
        std::fs::write(
            scene.0.join("scene.json"),
            r#"{ "CONTROLS": [ { "NAME": "level", "TYPE": "slider", "DEFAULT": 0.5 } ] }"#,
        )?;
        std::fs::write(
            scene.0.join("main.glsl"),
            "vec4 renderMain() { return vec4(level, 0.0, 0.0, 1.0); }",
        )?;
        let headless = match strobe_gfx::Headless::new(strobe_gfx::Api::DesktopCore33) {
            Ok(headless) => headless,
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no headless context ({error})"));
                return Ok(());
            }
            Err(error) => return Err(anyhow::anyhow!("headless context required: {error}")),
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut audio = AudioInput::new(false);
        let mut session = Session::load(gl, &caps, &scene.0, "start", [16, 16], 0.0, &mut audio)
            .map_err(|e| anyhow::anyhow!("load failed: {e}"))?;
        let level = session
            .controls
            .find("level")
            .ok_or_else(|| anyhow::anyhow!("no level control"))?;
        // The scene's starting look (`default`) has the level at 0.8, and
        // the operator's "Peak" at 0.2, recalled last.
        session.controls.set(level, None, &[0.8]);
        let _ = session.capture_preset(preset::STARTUP);
        session.controls.set(level, None, &[0.2]);
        let _ = session.capture_preset("Peak");
        assert_eq!(session.active_preset.as_deref(), Some("Peak"), "set up");
        session.reset_to_start();
        assert_eq!(
            target(&session, "level"),
            Some(0.8),
            "the look the scene starts with, as a load or a cue with no preset gives"
        );
        assert_eq!(
            session.active_preset, None,
            "no preset is active, so storing a fav now stores none"
        );
        Ok(())
    }

    #[test]
    fn a_startup_presets_media_outside_the_scene_folder_is_not_opened_at_load() -> anyhow::Result<()>
    {
        let dir = std::env::temp_dir().join(format!(
            "strobe-session-startup-media-{}.synScene",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir)?;
        let scene = TempScene(dir);
        std::fs::write(scene.0.join("scene.json"), "{}")?;
        std::fs::write(
            scene.0.join("main.glsl"),
            "vec4 renderMain() { return vec4(0.0, 0.0, 0.0, 1.0); }",
        )?;
        let headless = match strobe_gfx::Headless::new(strobe_gfx::Api::DesktopCore33) {
            Ok(headless) => headless,
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no headless context ({error})"));
                return Ok(());
            }
            Err(error) => return Err(anyhow::anyhow!("headless context required: {error}")),
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut audio = AudioInput::new(false);
        let mut session = Session::load(gl, &caps, &scene.0, "start", [16, 16], 0.0, &mut audio)
            .map_err(|e| anyhow::anyhow!("load failed: {e}"))?;
        let with = |media: &str| {
            Preset::capture(
                preset::STARTUP,
                &session.controls,
                &session.meta,
                preset::Channels::default(),
            )
            .with_media(&scene.0, Some(std::path::Path::new(media)))
        };
        for hostile in [
            "camera:USB Cam",
            "//host/share/x.png",
            "C:/Windows/x.png",
            "/etc/x.png",
            "../x.png",
        ] {
            let startup = with(hostile);
            session.preset_names = vec![preset::STARTUP.to_string()];
            session.presets = vec![startup];
            assert_eq!(
                session.startup_media(),
                None,
                "{hostile:?} must not reach startup_media"
            );
        }
        session.presets = vec![with("loops/rain.png")];
        assert_eq!(
            session.startup_media(),
            Some(scene.0.join("loops/rain.png")),
            "a folder-relative path still applies"
        );
        Ok(())
    }

    /// An import of a one-pass shader that shows `iMouse`: red and green are
    /// its position over the picture, blue is half for `z` positive and half
    /// more for `w` positive.
    fn mouse_import(tag: &str) -> anyhow::Result<TempScene> {
        let json = serde_json::json!({
            "ver": "0.1",
            "info": { "id": "Tst900", "name": "mouse", "username": "strobe-tests" },
            "renderpass": [ { "type": "image", "name": "Image", "inputs": [], "outputs": [],
                "code": "void mainImage(out vec4 c, in vec2 p) {\n\
                         c = vec4(iMouse.x / iResolution.x, iMouse.y / iResolution.y,\n\
                         (iMouse.z > 0.0 ? 0.5 : 0.0) + (iMouse.w > 0.0 ? 0.5 : 0.0), 1.0); }\n" } ]
        })
        .to_string();
        let shader = strobe_shadertoy::Shader::from_json(&json)?;
        let converted = strobe_shadertoy::convert(&shader, &strobe_shadertoy::Options::default())?;
        let library =
            std::env::temp_dir().join(format!("strobe-session-mouse-{tag}-{}", std::process::id()));
        let dir = strobe_shadertoy::convert::write(&converted, &library, true)?;
        Ok(TempScene(library.join(dir.file_name().unwrap_or_default())))
    }

    #[test]
    fn a_short_run_up_gives_the_picture_the_whole_one_does() -> anyhow::Result<()> {
        // D1177: a scene that draws from no earlier frame gets two frames,
        // and the picture has to be the one all ninety give. Every scene of
        // the library, and of `STROBE_RUN_UP_LIBRARY` when it names another.
        use crate::thumbnails::{DT, frames, run_up};
        let headless = match strobe_gfx::Headless::new(strobe_gfx::Api::DesktopCore33) {
            Ok(headless) => headless,
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no headless context ({error})"));
                return Ok(());
            }
            Err(error) => return Err(anyhow::anyhow!("headless context required: {error}")),
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let foreign = std::env::var_os("STROBE_RUN_UP_LIBRARY").is_some();
        let library = std::env::var_os("STROBE_RUN_UP_LIBRARY").map_or_else(
            || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scenes"),
            PathBuf::from,
        );
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&library)?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|dir| dir.join("scene.json").is_file())
            .collect();
        dirs.sort();
        let (mut short_ones, mut wrong) = (0, Vec::new());
        for dir in &dirs {
            let name = dir.file_name().unwrap_or_default().to_string_lossy();
            let load = || {
                let mut audio = crate::thumbnails::sound();
                Session::load(gl, &caps, dir, &name, [64, 36], 0.0, &mut audio)
                    .map(|session| (session, audio))
                    .map_err(|e| anyhow::anyhow!("{name}: {e}"))
            };
            let (mut short, mut sound) = match load() {
                Ok(short) => short,
                Err(error) if foreign => {
                    eprintln!("left out: {error}");
                    continue;
                }
                Err(error) => return Err(error),
            };
            let up = run_up(short.draws_history(), short.is_scripted());
            if up.skipped == 0 {
                continue;
            }
            short_ones += 1;
            let (mut whole, mut whole_sound) = load()?;
            for session in [&mut short, &mut whole] {
                session.player.finish_media_loading();
            }
            for _ in 0..up.skipped {
                sound.advance(up.dt);
                short.skip_frame(up.dt, &mut sound);
            }
            for _ in 0..up.left {
                sound.advance(up.dt);
                short.advance(up.dt, &mut sound, Mouse::default(), [0.0; 4]);
            }
            for _ in 0..frames() {
                whole_sound.advance(DT);
                whole.advance(DT, &mut whole_sound, Mouse::default(), [0.0; 4]);
            }
            if short.player.read_output() != whole.player.read_output() {
                wrong.push(name.to_string());
            }
        }
        assert!(short_ones > 0, "none of {} is stateless", dirs.len());
        assert!(
            wrong.is_empty(),
            "of {short_ones} with a short run-up these differ: {wrong:?}"
        );
        Ok(())
    }

    #[test]
    fn a_scene_moves_on_once_a_frame_however_many_steps_it_is_drawn_in() -> anyhow::Result<()> {
        use strobe_gfx::slices::{Budget, Cost};
        let scene = mouse_import("slices")?;
        let headless = match strobe_gfx::Headless::new(strobe_gfx::Api::DesktopCore33) {
            Ok(headless) => headless,
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no headless context ({error})"));
                return Ok(());
            }
            Err(error) => return Err(anyhow::anyhow!("headless context required: {error}")),
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut audio = AudioInput::new(false);
        let mut load = || {
            Session::load(gl, &caps, &scene.0, "start", [64, 64], 0.0, &mut audio)
                .map_err(|e| anyhow::anyhow!("load failed: {e}"))
        };
        let (mut whole, mut sliced) = (load()?, load()?);
        let mut pacer = Pacer::new(sliced.player.pass_count());
        let budget = Budget {
            gpu: std::time::Duration::from_micros(1),
            probe: 256,
            first: 256,
            share_probes: true,
        };
        for _ in 0..3 {
            whole.advance(0.1, &mut audio, Mouse::default(), [0.0; 4]);
            let mut steps = 0;
            loop {
                pacer.begin(budget);
                let done =
                    sliced.advance_slices(0.1, &mut audio, Mouse::default(), [0.0; 4], &mut pacer);
                pacer.took(Cost::Measured(budget.gpu));
                steps += 1;
                if done {
                    break;
                }
                anyhow::ensure!(steps < 1000, "never finished");
            }
            assert!(steps > 2, "in more than one step: {steps}");
            assert!(
                (whole.time() - sliced.time()).abs() < 1e-6,
                "one frame's time, not one a step: {} and {}",
                whole.time(),
                sliced.time()
            );
            assert_eq!(whole.frame, sliced.frame, "and one frame");
            assert_eq!(
                whole.player.read_output(),
                sliced.player.read_output(),
                "the same picture"
            );
        }
        Ok(())
    }

    #[test]
    fn an_imports_mouse_pad_and_click_drive_its_imouse_as_shadertoy_gives_it() -> anyhow::Result<()>
    {
        let scene = mouse_import("controls")?;
        let headless = match strobe_gfx::Headless::new(strobe_gfx::Api::DesktopCore33) {
            Ok(headless) => headless,
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no headless context ({error})"));
                return Ok(());
            }
            Err(error) => return Err(anyhow::anyhow!("headless context required: {error}")),
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut audio = AudioInput::new(false);
        let mut session = Session::load(gl, &caps, &scene.0, "start", [16, 16], 0.0, &mut audio)
            .map_err(|e| anyhow::anyhow!("load failed: {e}"))?;
        let pad = session
            .controls
            .find("st_mouse_pad")
            .ok_or_else(|| anyhow::anyhow!("the import has no Mouse pad"))?;
        let click = session
            .controls
            .find("st_mouse_click")
            .ok_or_else(|| anyhow::anyhow!("the import has no Click"))?;
        let centre = |session: &Session| {
            let pixels = session.player.read_output();
            let at = (8 * 16 + 8) * 4;
            [pixels[at], pixels[at + 1], pixels[at + 2]]
        };
        let mut frame = |session: &mut Session| {
            session.advance(1.0 / 60.0, &mut audio, Mouse::default(), [0.0; 4]);
            centre(session)
        };
        let idle = frame(&mut session);
        anyhow::ensure!(idle == [0, 0, 0], "nothing pressed: {idle:?}");

        session.controls.set(pad, None, &[0.25, 0.75]);
        session.controls.set(click, None, &[1.0]);
        session.controls.tick(0.0);
        let pressed = frame(&mut session);
        anyhow::ensure!(
            pressed[0].abs_diff(64) <= 2 && pressed[1].abs_diff(191) <= 2 && pressed[2] >= 253,
            "the press frame: xy at the pad, z and w both positive: {pressed:?}"
        );
        let held = frame(&mut session);
        anyhow::ensure!(
            held[2].abs_diff(128) <= 2,
            "held: z positive, w no longer: {held:?}"
        );
        session.controls.set(pad, None, &[0.5, 0.5]);
        session.controls.tick(0.0);
        let dragged = frame(&mut session);
        anyhow::ensure!(
            dragged[0].abs_diff(128) <= 2 && dragged[1].abs_diff(128) <= 2,
            "the pad drags xy: {dragged:?}"
        );
        session.controls.set(click, None, &[0.0]);
        session.controls.tick(0.0);
        let released = frame(&mut session);
        anyhow::ensure!(
            released[0].abs_diff(128) <= 2 && released[2] == 0,
            "released: xy kept, z and w not positive: {released:?}"
        );
        Ok(())
    }

    /// The spacing of `f32` values just above `x` (for `x >= 0`).
    fn ulp(x: f32) -> f32 {
        f32::from_bits(x.to_bits() + 1) - x
    }

    #[test]
    fn the_scene_clock_keeps_real_time_four_hours_in() -> anyhow::Result<()> {
        // D391: summed in f32, 4 h of frames read 14355.02 at 60 fps and
        // 14210.39 at 144, and each frame stepped 0.0166016 (60 fps) and
        // 0.0068359 (144 fps) instead of 1/60 and 1/144.
        for fps in [60_u32, 144] {
            let frames = 4 * 3600 * fps;
            let dt = 1.0 / fps as f32;
            let mut clock = SceneClock::at(0.0);
            for _ in 0..frames {
                clock.advance(dt);
            }
            let exact = |frames: u32| f64::from(frames) * f64::from(dt);
            let at = clock.seconds();
            let error = (f64::from(at) - exact(frames)).abs();
            anyhow::ensure!(
                error <= f64::from(ulp(at)) / 2.0,
                "{fps} fps, 4 h in: TIME {at}, exact {}, error {error}",
                exact(frames)
            );
            let mut steps = (f32::MAX, f32::MIN);
            for _ in 0..fps {
                let before = clock.seconds();
                clock.advance(dt);
                let step = clock.seconds() - before;
                steps = (steps.0.min(step), steps.1.max(step));
            }
            anyhow::ensure!(
                steps.0 >= dt - ulp(at) && steps.1 <= dt + ulp(at),
                "{fps} fps, 4 h in: a frame steps {steps:?}, not {dt} to one f32 step"
            );
        }
        Ok(())
    }

    #[test]
    fn the_scene_clock_counts_from_its_start() {
        let mut clock = SceneClock::at(2.0);
        clock.advance(0.5);
        assert!(
            (clock.seconds() - 2.5).abs() < f32::EPSILON,
            "2 s plus half a second, got {}",
            clock.seconds()
        );
    }

    #[test]
    fn full_scale_follows_the_window() {
        assert_eq!(render_size([1920, 1080], 1.0, 8192), [1920, 1080], "full");
    }

    #[test]
    fn half_scale_is_a_quarter_of_the_pixels() {
        assert_eq!(render_size([1920, 1080], 0.5, 8192), [960, 540], "half");
    }

    #[test]
    fn scale_is_clamped_and_sizes_have_a_floor_and_a_ceiling() {
        assert_eq!(
            render_size([1000, 1000], 0.0, 8192),
            [250, 250],
            "floor 0.25"
        );
        assert_eq!(render_size([0, 0], 1.0, 8192), [16, 16], "zero window");
        assert_eq!(render_size([9000, 100], 1.0, 4096), [4096, 100], "max edge");
        assert!((clamp_scale(f32::NAN) - 1.0).abs() < f32::EPSILON, "NaN");
    }
}

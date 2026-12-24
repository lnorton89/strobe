// ============================================================================
// Module:       strobe_gfx::player
// Description:  Runs one scene: compiles its pass programs, owns its render
//               targets, and renders every pass each frame.
//
// Dependencies: strobe-scene (definition, assembly, controls); crate::gl,
//               crate::caps; image (scene image files)
// ============================================================================

//! The scene player.
//!
//! ## What a frame does
//!
//! For each pass in order: bind its target, set its uniforms, bind its
//! samplers, draw one triangle. The last pass writes the frame that
//! reaches the screen, and becomes `syn_FinalPass` for the next frame.
//!
//! ## Which frame a pass target reads
//!
//! Pass `i` sampling target `j`:
//!
//! - `j < i` reads what `j` rendered *this* frame;
//! - `j >= i` reads what `j` rendered *last* frame — including `j == i`,
//!   which is only artefact-free when that pass is `DOUBLE_BUFFER`, as the
//!   SSF documentation says.
//!
//! A double-buffered pass keeps two textures and alternates which one it
//! writes; everything else keeps one. The final pass is always double
//! buffered, because every scene can read `syn_FinalPass` while drawing it.
//!
//! ## Per-frame cost
//!
//! Every uniform location and sampler unit is resolved when the program is
//! linked; a frame sets values through those cached locations and binds
//! only samplers the program actually uses. Nothing allocates per frame.
//! Each pass is announced to the [`PassObserver`], if the app set one, for
//! the crash report's `pass` line (D811).

use crate::assets::{self, AssetProblem, MediaRequest};
use crate::caps::{Caps, FloatPrecision};
use crate::gl::{
    CacheLookup, Format, Framebuffer, Gl, LinkFailure, Program, Sampling, Stage, Texture,
    VertexArray,
};
use crate::helper::{Answer, Ticket};
use crate::media::Media;
use crate::readback::{FinalPassReader, PictureRead};
use crate::slices::{Pacer, next_box};
use std::path::Path;
use std::rc::Rc;
use strobe_scene::SceneFolder;
use strobe_scene::assemble::{self, ErrorSite, ExtraType, PassIndex, Request};
use strobe_scene::audio::SCALARS;
use strobe_scene::control::{ControlBank, UniformValue};
use strobe_scene::scene::{Filter, ImageDef, PassDef, SceneDef, Wrap};

/// Told the index of each pass as a player starts drawing it, and `None`
/// when a frame's passes are done (D811). The app hands in
/// `strobe_diag::context::note_pass`, so a crash report says which pass a
/// driver fault happened in; this crate cannot call it itself, since the
/// browser build takes the renderer without strobe-diag. A plain function
/// pointer, called with no allocation, so the per-frame cost is one load
/// and one call per pass. Players on several threads all call it; the
/// app's observer clears only a pass the calling thread noted.
pub type PassObserver = fn(Option<u32>);

/// The process's pass observer, set once.
static PASS_OBSERVER: std::sync::OnceLock<PassObserver> = std::sync::OnceLock::new();

/// Sets the function every player tells about each pass it starts. Once
/// per process: a second call is refused and returns `false`.
pub fn observe_passes(observer: PassObserver) -> bool {
    PASS_OBSERVER.set(observer).is_ok()
}

/// Tells the observer, if there is one, which pass is starting.
fn tell_pass(pass: Option<u32>) {
    if let Some(observer) = PASS_OBSERVER.get() {
        observer(pass);
    }
}

/// Why a scene could not be prepared.
#[derive(Debug, thiserror::Error)]
pub enum PlayerError {
    /// A pass program failed to compile or link.
    #[error("pass {pass}: {message}")]
    Program {
        /// The pass index.
        pass: usize,
        /// The driver's log, with user-code lines mapped to `main.glsl`.
        message: String,
    },
    /// GL refused to allocate a resource.
    #[error("GL resource: {0}")]
    Resource(String),
    /// The library's preparation behind a playing scene got no program from
    /// the link helper (it was late, too slow, ended, or off) and does not
    /// build one on the frame thread, where it would freeze the show. The
    /// scene is not broken: it is skipped for this run and loads when asked
    /// for. Never shown as a scene's own error.
    #[error("{0}")]
    Deferred(String),
}

/// How programs are built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// One specialised program per pass (`true`), or one shared program
    /// branching on a `PASSINDEX` uniform (`false`). A scene with
    /// `PASS_SOURCES` has a different source per pass, so it is always
    /// built per pass whatever this says (a warning is logged).
    pub specialise_passes: bool,
    /// Storage for `FLOAT` passes.
    pub float_precision: FloatPrecision,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            specialise_passes: true,
            float_precision: FloatPrecision::default(),
        }
    }
}

/// Mouse state, in SSF's uniform shapes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Mouse {
    /// `_mouse`: Shadertoy `iMouse` (x, y, click x, click y) in pixels.
    pub mouse: [f32; 4],
    /// `_click`: left, right, middle held.
    pub click: [f32; 3],
    /// `_muv`: position, 0..1.
    pub muv: [f32; 2],
    /// `_muvc`: position, aspect-corrected and centred.
    pub muvc: [f32; 2],
}

/// Everything that varies per frame.
#[derive(Debug, Clone, Copy)]
pub struct FrameInputs<'a> {
    /// `TIME`, seconds.
    pub time: f32,
    /// `FRAMECOUNT`.
    pub frame: u64,
    /// Mouse uniforms.
    pub mouse: Mouse,
    /// Audio scalars, in [`SCALARS`] order.
    pub audio: &'a [f32],
    /// The scene's controls.
    pub controls: &'a ControlBank,
    /// Transition uniform values, in the scene's declaration order.
    pub transitions: &'a [f32],
}

/// The audio data behind `syn_Spectrum` and `syn_LevelTrail`, as plain
/// slices so this crate needs nothing from the audio crate.
///
/// One `[r, g, b, a]` per texel, every channel `0..1` (clamped on upload).
/// What each channel means is the audio crate's contract; the renderer only
/// moves the texels. A slice whose length differs from the texture's
/// reallocates that texture once, so layouts other than 256 work.
#[derive(Debug, Clone, Copy)]
pub struct AudioTextures<'a> {
    /// `syn_Spectrum`.
    pub spectrum: &'a [[f32; 4]],
    /// `syn_LevelTrail`.
    pub level_trail: &'a [[f32; 4]],
    /// The browser-matched Shadertoy audio texture (`strobe_ShadertoyAudio`):
    /// 512x2 bytes of R8, the spectrum row then the waveform row, exactly
    /// what the audio crate's `AudioFrame::shadertoy` holds. When it is
    /// `Some` with exactly that length it is uploaded as given; otherwise
    /// (`None`, or any other length) the texture is resampled from
    /// `spectrum` as before.
    pub shadertoy: Option<&'a [u8]>,
}

/// A texture and the framebuffer that renders into it.
#[derive(Debug)]
struct Target {
    texture: Texture,
    fbo: Framebuffer,
}

/// Where a sampler's texture comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    FinalPass,
    Media,
    Spectrum,
    LevelTrail,
    /// The Shadertoy audio texture, `strobe_ShadertoyAudio`.
    ShadertoyAudio,
    Pass(usize),
    Image(usize),
    /// A declared cube map, by its position in `SceneDef::cubemaps`. Like
    /// every active sampler it has a unit of its own, so a samplerCube never
    /// shares a unit with a sampler2D, which GL rejects at draw time.
    Cubemap(usize),
}

type Loc = Option<glow::UniformLocation>;

/// A linked program with every location it needs resolved.
#[derive(Debug)]
struct Compiled {
    program: Program,
    rendersize: Loc,
    time: Loc,
    framecount: Loc,
    date: Loc,
    /// `strobe_VrEye`, `strobe_VrBasis` and `strobe_VrTan` (D761).
    vr: [Loc; 3],
    fit_or_fill: Loc,
    import_clock: Loc,
    sample_rate: Loc,
    passindex: Loc,
    mouse: [Loc; 4],
    media_type: Loc,
    audio: Vec<Loc>,
    controls: Vec<Loc>,
    transitions: Vec<Loc>,
    /// Script-created uniforms, in the order the player was built with.
    extras: Vec<(Loc, ExtraType)>,
    /// Active samplers and their units.
    samplers: Vec<(Source, u32)>,
    /// The units that read a pass through an alias (I-15), as unit, pass and
    /// the alias's position in that pass. Each also has an entry in
    /// `samplers`, so everything that asks what a program reads sees it.
    alias_units: Vec<(u32, usize, usize)>,
}

/// One pass's runtime state.
#[derive(Debug)]
struct PassState {
    program: Rc<Compiled>,
    /// One target, or two when double-buffered.
    targets: Vec<Target>,
    /// Index into `targets` holding the most recent output.
    current: usize,
    size: [i32; 2],
    mipmap: bool,
    /// Set by [`ScenePlayer::allocate_passes`] on a pass whose size a resize
    /// left unchanged: it has no targets of its own yet and takes the old
    /// pass's, contents and current buffer included, in
    /// [`adopt_unchanged`] (D287).
    awaiting_adoption: bool,
    /// It is double-buffered and its second target is still to be made: a
    /// build in steps makes one a step (D1177).
    owes_target: bool,
}

/// A scene, compiled and ready to render.
#[derive(Debug)]
pub struct ScenePlayer {
    gl: Gl,
    caps: Caps,
    options: Options,
    def: SceneDef,
    passes: Vec<PassState>,
    finals: [Target; 2],
    final_current: usize,
    /// The size the final pass renders at: `requested`, unless the scene
    /// pins its final pass (D280).
    render_size: [i32; 2],
    /// The size the host last asked for.
    requested: [i32; 2],
    /// The size the final pass is pinned to, decided once from the scene's
    /// passes and shader ([`strobe_scene::pin`], D280).
    pinned: Option<[i32; 2]>,
    /// The scene's own full-frame size when the render scale may shrink it,
    /// decided with `pinned` ([`strobe_scene::pin::scalable_frame`], D1240).
    frame: Option<[i32; 2]>,
    /// The fraction of `frame` it is drawn at, 0 to 1; 1 without a frame.
    frame_scale: f32,
    vao: VertexArray,
    black: Texture,
    spectrum: Texture,
    level_trail: Texture,
    shadertoy_audio: Texture,
    images: Vec<Texture>,
    /// One slot per declared cube map; `None` where it failed to load, and
    /// the sampler then reads `black_cube`.
    cubemaps: Vec<Option<Texture>>,
    black_cube: Texture,
    /// The picture behind `syn_Media` (D186).
    media: Media,
    /// A replacement still decoding; it takes over when its first picture
    /// lands, so changing media never flashes black.
    incoming: Option<Media>,
    /// The scene's own `MEDIA`, resolved, for [`Self::choose_media`] to go
    /// back to.
    scene_media: Option<MediaRequest>,
    /// Whether any pass reads `syn_Media` or `syn_MediaType`.
    reads_media: bool,
    /// Assets that did not load, waiting to be reported ([`Self::take_asset_problems`]).
    problems: Vec<AssetProblem>,
    audio: AudioUpload,
    /// What `strobe_Date` holds, when the host has set it; otherwise the
    /// player reads the wall clock (UTC) each frame.
    date: Option<[f32; 4]>,
    /// The headset eye this player draws for in VR's immersive mode (D761),
    /// or `None` for the plain forward camera.
    view: Option<crate::vr::Eye>,
    /// The Fit or Fill meta control (`_Fit_or_Fill`): fill (cover) unless
    /// the host says fit (D578).
    fill: bool,
    /// A Shadertoy import's `iTime` as the host sums it (I-08), or `None`
    /// to leave the import on its clock pass.
    import_clock: Option<f32>,
    /// The audio analyser's sample rate in Hz, 0 for none
    /// (`strobe_SampleRate`, I-09).
    sample_rate: f32,
    /// Uniforms a script creates, declared in every pass program.
    extras: Vec<(String, ExtraType)>,
    /// This frame's values for `extras`, in the same order.
    extra_values: Vec<[f32; 4]>,
    /// One sampler object per alias of each pass, `[pass][alias]` (I-15).
    alias_samplers: Vec<Vec<crate::gl::Sampler>>,
    /// The asynchronous 64x36 readback behind `textureFinalPass`, when a
    /// host asked for it ([`ScenePlayer::enable_final_pass_readback`]).
    readback: Option<FinalPassReader>,
    /// Set while a rebuild has left the player without targets, because
    /// neither the new size nor the old could be had: whether it had a
    /// readback, for the rebuild that succeeds to make again.
    starved: Option<bool>,
    /// How far a frame drawn in slices has got ([`ScenePlayer::render_slices`]);
    /// `None` between frames.
    slicing: Option<Slicing>,
}

/// How [`ScenePlayer::allocate_pass`] makes a pass's targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Making {
    /// All of them, at the pass's size.
    Whole,
    /// The first, one texel in size with `probe` (D1119), for a build in
    /// steps.
    Step { probe: bool },
}

/// Where the next slice of a frame goes (D1177).
#[derive(Debug, Clone, Copy, Default)]
struct Slicing {
    pass: usize,
    /// The next box's corner in the pass's target.
    at: [i32; 2],
    /// The pass is drawn and its mip levels are due.
    mips: bool,
}

/// What the audio texture upload path keeps between frames.
#[derive(Debug, Default)]
struct AudioUpload {
    /// Whether any pass samples `syn_Spectrum`, `syn_LevelTrail` or
    /// `strobe_ShadertoyAudio`; a texture nothing reads is never uploaded.
    wanted: [bool; 3],
    /// 8-bit staging for each texture, sized once.
    staging: [Vec<u8>; 3],
    /// Set after a failed upload so the log gets one line, not one a frame.
    failed: bool,
}

impl ScenePlayer {
    /// Compiles `scene` and allocates its targets at `render_size`.
    pub fn new(
        gl: &Gl,
        caps: &Caps,
        scene: &SceneFolder,
        render_size: [i32; 2],
        options: Options,
    ) -> Result<Self, PlayerError> {
        Self::with_extras(gl, caps, scene, render_size, options, &[])
    }

    /// [`Self::new`] for a scene whose script creates uniforms.
    ///
    /// `extras` are the script's `(name, type)` pairs. They are declared in
    /// every pass program and their locations resolved at link time, like
    /// every other uniform, so setting them each frame
    /// ([`Self::set_script_uniforms`]) costs no lookups. All of this happens
    /// here, at load: a show never compiles a shader while it plays. The
    /// host seals the script's uniforms right after, so a uniform created
    /// later is refused rather than answered with a rebuild (D161).
    pub fn with_extras(
        gl: &Gl,
        caps: &Caps,
        scene: &SceneFolder,
        render_size: [i32; 2],
        options: Options,
        extras: &[(String, ExtraType)],
    ) -> Result<Self, PlayerError> {
        Self::begin(gl, caps, scene, render_size, options, extras)?.finish(gl, caps)
    }

    /// Starts building `scene`: every pass's shader is handed to the driver
    /// to compile and link, and nothing waits for it (D555). On a driver
    /// that compiles in the background ([`Gl::compiles_in_parallel`]) this
    /// returns in milliseconds while the work goes on, so the host can keep
    /// drawing, poll [`PendingPlayer::ready`] once a frame, and call
    /// [`PendingPlayer::finish`] when it says yes. Elsewhere `finish` just
    /// waits. [`Self::with_extras`] is `begin` then `finish`.
    pub fn begin(
        gl: &Gl,
        caps: &Caps,
        scene: &SceneFolder,
        render_size: [i32; 2],
        options: Options,
        extras: &[(String, ExtraType)],
    ) -> Result<PendingPlayer, PlayerError> {
        Self::begin_with(
            gl,
            caps,
            scene,
            render_size,
            options,
            extras,
            Handover::default(),
        )
    }

    /// The fragment text of every pass of `scene` for `dialect`, when it
    /// can be made without the script's uniforms and shared by all passes:
    /// any thread may make it, so a host that reads the scene on a worker
    /// has it ready for [`Handover::fragments`] (G-15, D1123). `None` for a
    /// scene whose passes have sources of their own.
    pub fn prepare_fragments(
        scene: &SceneFolder,
        dialect: strobe_scene::assemble::Dialect,
        options: &Options,
    ) -> Option<Vec<String>> {
        (scene.def.pass_sources.is_none() && options.specialise_passes)
            .then(|| assemble::fragments_per_pass(&scene.def, scene.shader_for(0), dialect, &[]))
    }

    /// What the program cache holds for each of `fragments`, looked up on
    /// any thread so the frame thread need not read the files (G-15,
    /// D1131). The keys are the ones `begin_with` would look up.
    pub fn prepare_binaries(
        cache: &crate::progcache::ProgramCache,
        dialect: strobe_scene::assemble::Dialect,
        fragments: &[String],
    ) -> Vec<crate::progcache::Preread> {
        let vertex = assemble::vertex(dialect);
        fragments
            .iter()
            .map(|fragment| {
                cache
                    .load(&cache.key(&vertex, fragment))
                    .map_or(crate::progcache::Preread::Absent, |binary| {
                        crate::progcache::Preread::Found(binary)
                    })
            })
            .collect()
    }

    /// [`Self::begin`] with what a host prepared ahead (`handover`).
    pub fn begin_with(
        gl: &Gl,
        caps: &Caps,
        scene: &SceneFolder,
        render_size: [i32; 2],
        options: Options,
        extras: &[(String, ExtraType)],
        handover: Handover,
    ) -> Result<PendingPlayer, PlayerError> {
        let def = scene.def.clone();
        let requested = [render_size[0].max(1), render_size[1].max(1)];
        let pinned = strobe_scene::pin::pinned_size(scene);
        let render_size = final_size(pinned, requested);
        check_absolute_sizes(&def, texture_limit(caps))?;

        let vertex_src = assemble::vertex(caps.dialect);
        // With a link helper (G-15) a cache miss is linked in the helper,
        // vertex stage and all; this thread compiles nothing then.
        let vertex = if gl.has_link_helper() {
            None
        } else {
            Some(
                gl.start_compile(Stage::Vertex, &vertex_src)
                    .map_err(|log| PlayerError::Program {
                        pass: 0,
                        message: format!("vertex: {log}"),
                    })?,
            )
        };

        // Different source per pass means different programs: sharing one
        // is not an option, so `PASS_SOURCES` overrides the benchmark's
        // shared mode rather than failing a whole library run.
        let per_pass_sources = def.pass_sources.is_some();
        if per_pass_sources && !options.specialise_passes {
            log::warn!(
                "{}: PASS_SOURCES gives each pass its own source, so its programs are built \
                 per pass even though a shared program was asked for",
                def.title
            );
        }
        let specialise = options.specialise_passes || per_pass_sources;
        let options = Options {
            specialise_passes: specialise,
            ..options
        };
        // Every program is started before any is waited on, so a driver
        // with compiler threads builds the passes side by side.
        let mut started: Vec<Started> = Vec::new();
        let mut pass_program = Vec::with_capacity(def.passes.len());
        // One text for every pass of a scene whose passes share a source
        // (D1123): built ahead when the script adds nothing to it, and once
        // here otherwise.
        let prepared = handover
            .fragments
            .filter(|texts| extras.is_empty() && texts.len() == def.passes.len());
        // What the cache held for those texts is only good for them.
        let mut binaries = prepared
            .is_some()
            .then_some(handover.binaries)
            .flatten()
            .filter(|found| found.len() == def.passes.len())
            .map(Vec::into_iter);
        let shared = (specialise && !per_pass_sources).then(|| {
            prepared.unwrap_or_else(|| {
                assemble::fragments_per_pass(&def, scene.shader_for(0), caps.dialect, extras)
            })
        });
        let mut shared = shared.map(|texts| texts.into_iter());
        for index in 0..def.passes.len() {
            if !specialise && !started.is_empty() {
                // The one shared program.
                pass_program.push(0);
                continue;
            }
            let pass_index = if specialise {
                PassIndex::Constant(index)
            } else {
                PassIndex::Uniform
            };
            let pass_watch = Watch::start();
            let source = match shared.as_mut().and_then(Iterator::next) {
                Some(text) => text,
                None => assemble::fragment(&Request {
                    scene: &def,
                    user_code: scene.shader_for(index),
                    dialect: caps.dialect,
                    pass_index,
                    extra: extras,
                }),
            };
            dump_fragment(&def.title, caps.dialect, index, &source);
            let assembled_ms = pass_watch.ms();
            let preread = if specialise && !per_pass_sources {
                binaries.as_mut().and_then(Iterator::next)
            } else {
                None
            };
            pass_program.push(started.len());
            let target = target_format(&def, index, caps, options.float_precision);
            let handed = if handover.deferred {
                // Looked up in the cache and handed over later, a few at a
                // time (`PendingPlayer::resolve`): each costs the frame
                // thread 1 to 2 ms, eleven of them one frame (D1123).
                Started {
                    build: Build::Waiting(preread),
                    store_key: None,
                    source,
                    user_code: scene.shader_for(index).to_string(),
                    file: scene.file_for(index).to_string(),
                    pass: index,
                    target,
                }
            } else {
                start_program(
                    gl,
                    vertex.as_ref(),
                    &vertex_src,
                    source,
                    scene.shader_for(index).to_string(),
                    scene.file_for(index).to_string(),
                    index,
                    target,
                    preread,
                    false,
                )?
            };
            // What a pass costs the frame thread to hand over, split (G-15,
            // D1123): the source text, then the cache lookup and the
            // submission inside `start_program`.
            log::debug!(
                "{}: pass {index}: handed over in {:.1} ms (source text {assembled_ms:.1} ms, {} bytes)",
                def.title,
                pass_watch.ms(),
                handed.source.len()
            );
            started.push(handed);
        }
        let made_new = started.iter().any(Started::is_made_new);
        Ok(PendingPlayer {
            scene: scene.clone(),
            def,
            requested,
            pinned,
            frame: strobe_scene::pin::scalable_frame(scene),
            render_size,
            options,
            extras: extras.to_vec(),
            vertex,
            vertex_source: Rc::from(vertex_src.as_str()),
            started,
            pass_program,
            made_new,
            clock: crate::gl::prime::now().map(|begun| Clock { begun, taken: None }),
            failed: None,
            pictures: spawn_pictures(scene),
            staged: None,
            trace: None,
            assembly: Assembly::default(),
            probe_sizes: false,
            silence: crate::silence::Silence::default(),
        })
    }

    /// The rest of a build once its programs are linked (or waited for):
    /// locations, textures, media and targets, all in this one call. A host
    /// that must not stall a frame calls [`PendingPlayer::advance`] with a
    /// budget first, so this has nothing left to do (D1117).
    fn assemble(mut pending: PendingPlayer, gl: &Gl, caps: &Caps) -> Result<Self, PlayerError> {
        pending.advance(gl, caps, None)?;
        pending.take_built()
    }

    /// Every pass program's `Compiled`, in pass order, from those finished.
    /// Then everything that is not a pass target: the pictures, cube maps,
    /// media, final targets and samplers. One step of a build (D1117).
    fn build_core(
        pending: &mut PendingPlayer,
        gl: &Gl,
        caps: &Caps,
        lap: &mut Lap,
    ) -> Result<(Self, Vec<Rc<Compiled>>), PlayerError> {
        let res = |e: String| PlayerError::Resource(e);
        // Whatever a host's per-frame staging has not uploaded goes up now.
        pending.stage(gl, usize::MAX, true);
        lap.mark("staged uploads");
        let staged = pending.staged.take().unwrap_or_default();
        // A scene with a pinned size (D280) has final targets of that size
        // even when parked at 1x1: a probe build makes them one texel too
        // (D1119); `reallocate` builds the real ones before it is shown.
        let render_size = if pending.probe_sizes {
            [1, 1]
        } else {
            pending.render_size
        };
        let (requested, pinned, options) = (pending.requested, pending.pinned, pending.options);
        let def = pending.def.clone();
        let extras = pending.extras.as_slice();
        let programs = pending
            .pass_program
            .iter()
            .map(|&i| {
                pending
                    .assembly
                    .finished
                    .get(i)
                    .map(Rc::clone)
                    .ok_or_else(|| PlayerError::Program {
                        pass: i,
                        message: "link: a pass has no program".to_string(),
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let scene = &pending.scene;

        let black = gl
            .texture_2d(
                1,
                1,
                Format::Rgba8,
                Sampling::LINEAR_CLAMP,
                Some(&[0, 0, 0, 255]),
            )
            .map_err(res)?;
        let spectrum = audio_texture(gl, caps, SILENT_SPECTRUM_WIDTH).map_err(res)?;
        let level_trail = audio_texture(gl, caps, SILENT_TRAIL_WIDTH).map_err(res)?;
        let samples = |wanted: Source| {
            programs
                .iter()
                .any(|program| program.samplers.iter().any(|(source, _)| *source == wanted))
        };
        let reads_media =
            samples(Source::Media) || programs.iter().any(|program| program.media_type.is_some());
        let audio = AudioUpload {
            wanted: [
                samples(Source::Spectrum),
                samples(Source::LevelTrail),
                samples(Source::ShadertoyAudio),
            ],
            ..AudioUpload::default()
        };
        // The Shadertoy audio texture is only worth its 1 KB when a shader
        // reads it. Until the first upload it holds silence: a dark
        // spectrum row and a waveform row at its centre.
        let shadertoy_audio = shadertoy_audio_texture(gl, audio.wanted[2]).map_err(res)?;
        lap.mark("audio and black textures");
        // A picture or cube map that will not load leaves its sampler black
        // and the scene running; the problem is handed to the host to
        // report. Real scenes name files that are not there (TORNADO T6: a
        // renamed PNG), and Synesthesia plays them.
        let mut problems = Vec::new();
        let images = staged
            .images
            .into_iter()
            .zip(&def.images)
            .map(|(staged, image)| match staged {
                StagedImage::Done(texture) => Ok(texture),
                StagedImage::Failed(message) => {
                    problems.push(AssetProblem {
                        asset: image.name.clone(),
                        path: image.path.clone(),
                        message,
                        action: None,
                    });
                    gl.texture_2d(
                        1,
                        1,
                        Format::Rgba8,
                        Sampling::LINEAR_CLAMP,
                        Some(&[0, 0, 0, 255]),
                    )
                    .map_err(res)
                }
                StagedImage::Uploading { .. } => Err(PlayerError::Resource(
                    "a picture was left half uploaded".to_string(),
                )),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let pictures = Pictures {
            images: Vec::new(),
            cubemaps: staged.cubemaps,
        };
        lap.mark("images");

        let black_face = [0_u8, 0, 0, 255];
        let black_cube = gl.texture_cube(1, [&black_face; 6], false).map_err(res)?;
        if !def.cubemaps.is_empty() && !caps.dialect.is_es() {
            gl.enable_seamless_cube_maps();
        }
        let cubemaps = def
            .cubemaps
            .iter()
            .zip(pictures.cubemaps)
            .map(|(cube, decoded)| {
                let loaded = decoded.and_then(|cut| {
                    let [a, b, c, d, e, f] = &cut.faces;
                    gl.texture_cube(cut.size as i32, [a, b, c, d, e, f].map(Vec::as_slice), true)
                });
                match loaded {
                    Ok(texture) => Some(texture),
                    Err(message) => {
                        problems.push(AssetProblem {
                            asset: cube.name.clone(),
                            path: cube.paths.join(", "),
                            message,
                            action: None,
                        });
                        None
                    }
                }
            })
            .collect::<Vec<_>>();
        lap.mark("cube maps");
        let scene_media = def
            .media
            .as_ref()
            .map(|media_def| MediaRequest::from_scene(&scene.dir, media_def));
        let media = match (&def.media, &scene_media) {
            (Some(media_def), Some(request)) => {
                Media::start(request.clone()).unwrap_or_else(|message| {
                    problems.push(AssetProblem {
                        asset: "syn_Media".to_string(),
                        path: media_def.path.clone(),
                        message,
                        action: None,
                    });
                    Media::none()
                })
            }
            (None, _) | (_, None) => Media::none(),
        };

        lap.mark("media start");
        let finals = [
            new_target(gl, render_size, Format::Rgba8, Sampling::LINEAR_CLAMP).map_err(res)?,
            new_target(gl, render_size, Format::Rgba8, Sampling::LINEAR_CLAMP).map_err(res)?,
        ];
        let vao = gl.vertex_array().map_err(res)?;
        lap.mark("final targets");

        // One sampler object per alias, made here with the rest of the
        // load; a frame only binds them (I-15).
        let alias_samplers = def
            .passes
            .iter()
            .map(|pass| {
                pass.aliases
                    .iter()
                    .map(|alias| {
                        let filter =
                            if alias.filter == Filter::Mipmap && pass.filter != Filter::Mipmap {
                                // A pass without mipmaps cannot be read through them.
                                Filter::Linear
                            } else {
                                alias.filter
                            };
                        gl.new_sampler(sampling_for(alias.wrap, filter))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(res)?;
        lap.mark("alias samplers");
        let player = Self {
            gl: gl.clone(),
            caps: caps.clone(),
            options,
            def,
            passes: Vec::new(),
            finals,
            final_current: 0,
            render_size,
            requested,
            pinned,
            frame: pending.frame,
            frame_scale: 1.0,
            vao,
            black,
            spectrum,
            level_trail,
            shadertoy_audio,
            images,
            cubemaps,
            black_cube,
            media,
            incoming: None,
            scene_media,
            reads_media,
            problems,
            audio,
            date: None,
            view: None,
            fill: true,
            import_clock: None,
            sample_rate: 0.0,
            extras: extras.to_vec(),
            extra_values: Vec::with_capacity(extras.len()),
            readback: None,
            starved: None,
            slicing: None,
            alias_samplers,
        };
        Ok((player, programs))
    }

    /// What the finished build says once, with the scene's problems: a FLOAT
    /// pass on a context that cannot render floats is 8-bit and a feedback
    /// simulation saturates (G-09).
    fn note_float_passes(&mut self, caps: &Caps) {
        if !caps.float_render {
            let floats: Vec<String> = self
                .def
                .passes
                .iter()
                .filter(|pass| pass.float)
                .map(|pass| pass.target.clone().unwrap_or_else(|| "output".to_string()))
                .collect();
            if !floats.is_empty() {
                self.problems.push(AssetProblem {
                    asset: floats.join(", "),
                    path: String::new(),
                    message: "this graphics driver cannot render floating-point targets, so FLOAT \
                              passes are stored as 8-bit and may look wrong"
                        .to_string(),
                    action: None,
                });
            }
        }
    }

    /// The scene being played.
    pub fn def(&self) -> &SceneDef {
        &self.def
    }

    /// Whether buffer pass `pass` has two targets: because the scene asked
    /// for `DOUBLE_BUFFER`, or because its program samples its own output
    /// (D203). `false` for the final pass and an index out of range.
    pub fn is_double_buffered(&self, pass: usize) -> bool {
        self.passes
            .get(pass)
            .is_some_and(|state| state.targets.len() == 2)
    }

    /// The size of each buffer pass's first target in pixels, read from the
    /// texture (`None` for the final pass and a released pass). For tests.
    pub fn target_sizes(&self) -> Vec<Option<[i32; 2]>> {
        self.passes
            .iter()
            .map(|pass| {
                pass.targets
                    .first()
                    .map(|target| [target.texture.width(), target.texture.height()])
            })
            .collect()
    }

    /// Hands over the assets that did not load since this was last called
    /// (a cube map, or the `syn_Media` picture), so the host can report
    /// them through its failure path. The scene keeps running without them:
    /// a failed cube map reads black. Allocates nothing when there are none.
    pub fn take_asset_problems(&mut self) -> Vec<AssetProblem> {
        std::mem::take(&mut self.problems)
    }

    /// Replaces the picture behind `IMAGES` entry `index` with the image in
    /// `encoded` (PNG or JPEG, told by its content), decoded and uploaded
    /// exactly as a file from the scene folder is (`load_image`): flipped,
    /// wrapped and filtered as the entry says. The browser sandbox's way in,
    /// where a scene's pictures are files a visitor added to the page and no
    /// folder exists to read them from (D554). A problem reported for that
    /// entry at load is withdrawn. On an error the old picture stays.
    pub fn replace_image(&mut self, index: usize, encoded: &[u8]) -> Result<(), PlayerError> {
        let Some(def) = self.def.images.get(index) else {
            return Err(PlayerError::Resource(format!(
                "the scene has no image {index}"
            )));
        };
        let opened = crate::assets::decode_bytes(encoded)
            .map_err(|e| PlayerError::Resource(format!("{}: {e}", def.path)))?;
        let texture = upload_image(&self.gl, opened, def)?;
        let name = def.name.clone();
        if let Some(slot) = self.images.get_mut(index) {
            *slot = texture;
        }
        self.problems.retain(|problem| problem.asset != name);
        Ok(())
    }

    /// Replaces cube map `index` (`CUBEMAPS` entry) with faces held in
    /// memory, each found by its path as the entry writes it, cut, checked
    /// and uploaded exactly as files from the scene folder are
    /// ([`assets::cubemap_from_bytes`]). The browser sandbox's way in, as
    /// [`Self::replace_image`] is for `IMAGES` (W-01). A problem reported
    /// for that entry at load is withdrawn. On an error the old cube stays.
    pub fn replace_cubemap(
        &mut self,
        index: usize,
        bytes: impl Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<(), PlayerError> {
        let Some(def) = self.def.cubemaps.get(index) else {
            return Err(PlayerError::Resource(format!(
                "the scene has no cube map {index}"
            )));
        };
        let cut = assets::cubemap_from_bytes(def, bytes)
            .map_err(|e| PlayerError::Resource(format!("cube map `{}`: {e}", def.name)))?;
        let [a, b, c, d, e, f] = &cut.faces;
        let texture = self
            .gl
            .texture_cube(cut.size as i32, [a, b, c, d, e, f].map(Vec::as_slice), true)
            .map_err(PlayerError::Resource)?;
        let name = def.name.clone();
        if let Some(slot) = self.cubemaps.get_mut(index) {
            *slot = Some(texture);
        }
        self.problems.retain(|problem| problem.asset != name);
        Ok(())
    }

    /// Shows the still picture in `encoded` (PNG or JPEG) behind `syn_Media`
    /// as the scene's own `MEDIA`, sampled, flipped and shrunk as its entry
    /// and a file from the folder would be, decoded and uploaded now with no
    /// thread: the browser sandbox's way in, whose build has no threads
    /// (W-01). A scene without `MEDIA` is an error. A problem reported for
    /// `syn_Media` at load is withdrawn. On an error the old picture stays.
    pub fn replace_media_still(&mut self, encoded: &[u8]) -> Result<(), PlayerError> {
        let Some(def) = self.def.media.as_ref() else {
            return Err(PlayerError::Resource("the scene has no MEDIA".to_string()));
        };
        let request = MediaRequest::from_scene(Path::new(""), def);
        let frame = assets::decode_frame_bytes(encoded, request.vflip)
            .map_err(|e| PlayerError::Resource(format!("{}: {e}", def.path)))?;
        let mut still = Media::still(&self.gl, request, frame);
        if let Some((message, _)) = still.take_failure() {
            return Err(PlayerError::Resource(format!("{}: {message}", def.path)));
        }
        self.media = still;
        self.incoming = None;
        self.problems.retain(|problem| problem.asset != "syn_Media");
        Ok(())
    }

    /// Shows the still picture in `encoded` behind `syn_Media` in place of
    /// the scene's own, as [`Self::choose_media`] shows a file the operator
    /// chose: sampled as the scene's `MEDIA` slot says, upright, decoded and
    /// uploaded at once with no thread. The browser sandbox's way to show a
    /// preset's media channel (D841); `label` is the picture's name, which
    /// [`Self::media_request`] then reports. A problem reported for
    /// `syn_Media` (the scene's own `MEDIA` missing, say) is withdrawn. On an
    /// error the old picture stays.
    pub fn choose_media_still(&mut self, label: &str, encoded: &[u8]) -> Result<(), PlayerError> {
        let (wrap, filter) = self.def.media_sampling;
        let request = MediaRequest {
            wrap,
            filter,
            ..MediaRequest::for_path(label)
        };
        let frame = assets::decode_frame_bytes(encoded, request.vflip)
            .map_err(|e| PlayerError::Resource(format!("{label}: {e}")))?;
        let mut still = Media::still(&self.gl, request, frame);
        if let Some((message, _)) = still.take_failure() {
            return Err(PlayerError::Resource(format!("{label}: {message}")));
        }
        self.media = still;
        self.incoming = None;
        self.problems.retain(|problem| problem.asset != "syn_Media");
        Ok(())
    }

    /// Shows `request` (a picture, or a folder of pictures) behind
    /// `syn_Media` in place of the scene's own. It decodes on a thread of
    /// its own; the old picture stays up until the first new one has landed,
    /// unless there is none yet (a scene just loaded), when the old one is
    /// dropped at once rather than flashed for a frame or two (T480 Task
    /// 26). A request that cannot start is recorded as an asset problem.
    pub fn set_media(&mut self, request: MediaRequest) {
        let path = request.path.display().to_string();
        log::info!("syn_Media: {path}");
        match Media::start(request) {
            Ok(media) if !self.media.has_picture() => {
                self.media = media;
                self.incoming = None;
            }
            Ok(media) => self.incoming = Some(media),
            Err(message) => self.problems.push(AssetProblem {
                asset: "syn_Media".to_string(),
                path,
                message,
                action: None,
            }),
        }
    }

    /// Shows `choice` behind `syn_Media`, or the scene's own media when it
    /// is `None` (no media at all if the scene has none). Asking for what is
    /// already showing or on its way does nothing, so a host can call this
    /// at every cue without restarting a decode (D217).
    pub fn choose_media(&mut self, choice: Option<MediaRequest>) {
        // The operator's media is sampled as the scene's `MEDIA` slot says.
        let (wrap, filter) = self.def.media_sampling;
        let wanted = match choice {
            Some(request) => Some(MediaRequest {
                wrap,
                filter,
                ..request
            }),
            None => self.scene_media.clone(),
        };
        if wanted.as_ref() == self.media_request() {
            return;
        }
        match wanted {
            Some(request) => self.set_media(request),
            None => {
                log::info!("syn_Media: none");
                self.incoming = None;
                self.media = Media::none();
            }
        }
    }

    /// Shows what `leader` shows behind `syn_Media`, so a second player of
    /// the same scene (a headset eye, D761) follows the operator's choice
    /// of media (D217, D223) as the output does (D860). Cheap to call every
    /// frame: when the two already agree it compares and returns, with no
    /// allocation. A choice goes through [`Self::choose_media`], so this
    /// player decodes its own copy, and a source that fails here is
    /// reported here, as it was there.
    pub fn follow_media(&mut self, leader: &Self) {
        if self.media_request() == leader.media_request() {
            return;
        }
        let choice = if leader.media_is_scenes_own() {
            None
        } else {
            leader.media_request().cloned()
        };
        self.choose_media(choice);
    }

    /// What `syn_Media` shows, or is about to: the replacement still
    /// decoding if there is one, else the current picture's source. `None`
    /// when the scene shows no media.
    pub fn media_request(&self) -> Option<&MediaRequest> {
        match &self.incoming {
            Some(incoming) => incoming.request(),
            None => self.media.request(),
        }
    }

    /// Whether the scene's shaders read `syn_Media` (or `syn_MediaType`) at
    /// all, so a host knows whether choosing media would show anywhere.
    pub fn reads_media(&self) -> bool {
        self.reads_media
    }

    /// Whether `syn_Media` shows the scene's own `MEDIA` (or nothing, for a
    /// scene without one), as opposed to a source chosen in its place.
    pub fn media_is_scenes_own(&self) -> bool {
        self.media_request() == self.scene_media.as_ref()
    }

    /// Waits for every picture still decoding to arrive and uploads it. For
    /// tests and the benchmark, whose frames must not depend on disk speed;
    /// a live host never calls it.
    pub fn finish_media_loading(&mut self) {
        let gl = self.gl.clone();
        if let Some(incoming) = self.incoming.as_mut() {
            incoming.finish(&gl);
        }
        self.promote_incoming();
        self.media.finish(&gl);
        self.collect_media_failure();
    }

    /// Waits up to `bound` for `syn_Media`'s first picture, without waiting
    /// for the rest of a video or a folder of pictures. A still is then
    /// complete. For measuring (strobe-autocontrol's rigs, D840), whose
    /// probes must not read black or the picture depending on the disk, and
    /// which must not stall for a long sequence's whole decode.
    pub fn finish_first_media(&mut self, bound: std::time::Duration) {
        let gl = self.gl.clone();
        if let Some(incoming) = self.incoming.as_mut() {
            incoming.finish_first(&gl, bound);
        }
        self.promote_incoming();
        self.media.finish_first(&gl, bound);
        self.collect_media_failure();
    }

    /// Whether `syn_Media` has a picture to show.
    pub fn media_ready(&self) -> bool {
        self.media.has_picture()
    }

    /// Whether any media is still decoding.
    pub fn media_loading(&self) -> bool {
        self.media.loading() || self.incoming.is_some()
    }

    /// Takes what has arrived of `syn_Media` without drawing, and says
    /// whether there is a picture of it or none to come. For a host that
    /// draws only a few frames (a thumbnail, D1177).
    pub fn take_media(&mut self) -> bool {
        self.poll_media();
        !self.reads_media || self.media_ready() || !self.media_loading()
    }

    /// Takes at most one arrived picture for each media being loaded.
    fn poll_media(&mut self) {
        let gl = self.gl.clone();
        if self.incoming.is_some() {
            if let Some(incoming) = self.incoming.as_mut() {
                incoming.poll(&gl, self.reads_media);
            }
            self.promote_incoming();
        }
        self.media.poll(&gl, self.reads_media);
        self.collect_media_failure();
    }

    /// Swaps in the replacement media once it has something to show, or
    /// drops it (with its failure) if it ended with nothing.
    fn promote_incoming(&mut self) {
        let ready = self
            .incoming
            .as_ref()
            .is_some_and(|incoming| incoming.has_picture() || !incoming.loading());
        if ready && let Some(mut incoming) = self.incoming.take() {
            if let Some((message, action)) = incoming.take_failure() {
                self.problems.push(AssetProblem {
                    asset: "syn_Media".to_string(),
                    path: incoming.label(),
                    message,
                    action,
                });
            }
            if incoming.has_picture() {
                self.media = incoming;
            }
        }
    }

    fn collect_media_failure(&mut self) {
        if let Some((message, action)) = self.media.take_failure() {
            self.problems.push(AssetProblem {
                asset: "syn_Media".to_string(),
                path: self.media.label(),
                message,
                action,
            });
        }
    }

    /// The script-created uniforms this player was built with.
    pub fn extras(&self) -> &[(String, ExtraType)] {
        &self.extras
    }

    /// Sets this frame's values for the script-created uniforms, in the
    /// order of [`Self::extras`]; a value past the list is ignored and a
    /// missing one is zero: it is set to zero, not left alone, because a
    /// uniform keeps the last value it was given. Copies into a buffer
    /// reused each frame, which holds one value per uniform.
    pub fn set_script_uniforms(&mut self, values: &[[f32; 4]]) {
        self.extra_values.clear();
        self.extra_values.extend(
            values
                .iter()
                .copied()
                .chain(std::iter::repeat([0.0; 4]))
                .take(self.extras.len()),
        );
    }

    /// Sets `strobe_Date` (Shadertoy's `iDate`): year, month 0 to 11, day
    /// 1 to 31, seconds since midnight. Until this is called the player
    /// reads the wall clock in UTC each frame, which is right for a shader
    /// that only needs *a* date and wrong by the time-zone offset for one
    /// that shows the time. A host that knows the local offset should call
    /// this every frame; tests call it to render deterministic frames.
    pub fn set_date(&mut self, date: [f32; 4]) {
        self.date = Some(date);
    }

    /// Sets the headset eye this player draws for (D761): `strobe_VrOrigin`
    /// and `strobe_VrDir` give its rays and `strobe_VrActive` is true. `None`
    /// (the default) is a forward camera at the origin, 60° high, so a scene
    /// written for VR also plays on a screen.
    pub fn set_view(&mut self, view: Option<crate::vr::Eye>) {
        self.view = view;
    }

    /// The VR eye uniforms for a pass `size` pixels big.
    fn set_view_uniforms(&self, gl: &Gl, program: &Compiled, size: [i32; 2]) {
        let [eye, basis, tangents] = &program.vr;
        if eye.is_none() && basis.is_none() && tangents.is_none() {
            return;
        }
        let view = self
            .view
            .unwrap_or_else(|| crate::vr::Eye::screen_camera(size));
        if let Some(loc) = eye {
            let [x, y, z] = view.position;
            let active = if self.view.is_some() { 1.0 } else { 0.0 };
            gl.uniform_vec4(loc, [x, y, z, active]);
        }
        if let Some(loc) = basis {
            gl.uniform_mat3(loc, &view.basis());
        }
        if let Some(loc) = tangents {
            gl.uniform_vec4(loc, view.tangents);
        }
    }

    /// Sets the Fit or Fill meta control, which `_ratioFix` and the media
    /// helpers read as `_Fit_or_Fill` (R18, D578): `true` covers the frame
    /// with a picture (Synesthesia's usual setting, and the default here),
    /// `false` fits it inside, letterboxed.
    pub fn set_fill(&mut self, fill: bool) {
        self.fill = fill;
    }

    /// Sets a Shadertoy import's `iTime` as the host sums it in `f64`
    /// (`strobe_ImportClock`, D701, I-08), or `None` to leave the import on
    /// its own clock pass. A scene that does not read it ignores it.
    pub fn set_import_clock(&mut self, time: Option<f32>) {
        self.import_clock = time;
    }

    /// Sets the audio analyser's sample rate in Hz, or 0 when there is none
    /// (`strobe_SampleRate`, I-09): a Shadertoy import reads it as
    /// `iSampleRate`, and 44100 in its place at 0. A scene that does not
    /// read it ignores it.
    pub fn set_sample_rate(&mut self, hz: f32) {
        self.sample_rate = if hz.is_finite() { hz.max(0.0) } else { 0.0 };
    }

    /// The resolution the final pass renders at, which is what
    /// [`Self::read_output`] returns and [`Self::present`] scales. It is the
    /// size last asked for, unless the scene pins its final pass (D280).
    pub fn render_size(&self) -> [i32; 2] {
        self.render_size
    }

    /// The render size the host last asked for ([`Self::new`],
    /// [`Self::resize`] or [`Self::resize_keeping`]). A host deciding
    /// whether to resize compares against this, not [`Self::render_size`],
    /// which a pinned scene keeps whatever it is asked.
    pub fn requested_size(&self) -> [i32; 2] {
        self.requested
    }

    /// The size the scene pins its final pass to, if it does (D280). The
    /// render scale then changes what this scene draws only through
    /// [`Self::resize_at`], and nothing at all when [`Self::ignores_scale`].
    pub fn pinned_size(&self) -> Option<[i32; 2]> {
        self.pinned
    }

    /// The size this scene draws at whatever the render scale, when that is
    /// so: its final pass is pinned (D280) and its frame counts on its own
    /// pixels (D1240).
    pub fn ignores_scale(&self) -> Option<[i32; 2]> {
        self.pinned.filter(|_| self.frame.is_none())
    }

    /// Whether the player is already sized for `render_size` with the
    /// scene's own frame at `scale`: what [`Self::resize_at`] would find
    /// nothing to do for.
    pub fn is_sized(&self, render_size: [i32; 2], scale: f32) -> bool {
        self.requested == render_size && self.frame_scale == self.usable_scale(scale)
    }

    /// `scale` as this scene can use it: never above its own frame's size,
    /// and always 1 for a scene without a frame that scales.
    fn usable_scale(&self, scale: f32) -> f32 {
        if self.frame.is_some() && scale.is_finite() {
            scale.clamp(MIN_FRAME_SCALE, 1.0)
        } else {
            1.0
        }
    }

    /// The final pass's size for a `requested` render size, with the scene's
    /// frame at the scale in force.
    fn final_size(&self, requested: [i32; 2]) -> [i32; 2] {
        final_size(self.pinned.map(|size| self.in_frame(size)), requested)
    }

    /// An absolute size at the scale in force: the scene's frame follows it
    /// (D1240), every other absolute size is what it says (D194).
    fn in_frame(&self, size: [i32; 2]) -> [i32; 2] {
        if self.frame == Some(size) {
            size.map(|edge| ((edge as f32 * self.frame_scale).round() as i32).max(1))
        } else {
            size
        }
    }

    /// `pass`'s size at `render_size` with the scale in force.
    fn pass_size(&self, pass: &PassDef, render_size: [i32; 2], extra: f32) -> [i32; 2] {
        match pass.fixed {
            Some(size) => self.in_frame(size),
            None => pass_size(pass, render_size, texture_limit(&self.caps), extra),
        }
    }

    /// Changes the render resolution. Pass contents restart from black,
    /// except for passes whose own size the resize does not change (a
    /// `FIXED_SIZE` or literal-size pass, D194), which keep their targets and
    /// what is in them (D287) unless a pass that does restart reads them: a
    /// Shadertoy import's buffers read the `st_frame` pass for `iFrame`, and
    /// buffers wiped to black need `iFrame` back at 0 to initialise again
    /// (D91). A `KEEP_ON_RESIZE` pass keeps what it holds even then (D495). A scene whose final pass is pinned (D280) draws at the same
    /// size whatever it is asked, so for it this only records the request.
    /// On failure the player is unchanged.
    pub fn resize(&mut self, render_size: [i32; 2]) -> Result<(), PlayerError> {
        self.resize_at(render_size, self.frame_scale)
    }

    /// [`Self::resize`] with the scene's own frame at `scale` (D1240): a
    /// root-sized literal pass, and a final pass pinned to it, are drawn at
    /// that fraction of their size, so the render scale lightens a scene that
    /// names its pixels. `render_size` already has the scale in it, for
    /// everything that follows the output. A scene without such a frame, or
    /// that counts on its size, ignores `scale`.
    pub fn resize_at(&mut self, render_size: [i32; 2], scale: f32) -> Result<(), PlayerError> {
        let before = self.frame_scale;
        self.frame_scale = self.usable_scale(scale);
        let resized = self.resize_in_frame(render_size, before);
        if resized.is_err() {
            self.frame_scale = before;
        }
        resized
    }

    /// The work of [`Self::resize_at`]: the new scale is in force, `before`
    /// is the one the targets were made at.
    fn resize_in_frame(&mut self, render_size: [i32; 2], before: f32) -> Result<(), PlayerError> {
        if self.starved.is_some() {
            return self.reallocate(render_size);
        }
        let requested = [render_size[0].max(1), render_size[1].max(1)];
        let rescaled = before != self.frame_scale;
        if requested == self.requested && !rescaled {
            return Ok(());
        }
        let render_size = self.final_size(requested);
        if render_size == self.render_size && !rescaled {
            self.requested = requested;
            return Ok(());
        }
        let finals = self.new_finals(render_size)?;
        let programs = self.passes.iter().map(|p| Rc::clone(&p.program)).collect();
        let restart = self.passes_to_restart(render_size);
        let mut passes = self.allocate_passes(programs, render_size, &self.passes, &restart)?;
        let readback = self.new_readback(render_size)?;
        // Nothing below can fail, so a failed allocation left the player as
        // it was. A pass whose size did not change keeps its targets (D287).
        self.slicing = None;
        adopt_unchanged(&mut self.passes, &mut passes);
        self.requested = requested;
        self.render_size = render_size;
        self.finals = finals;
        self.passes = passes;
        self.readback = readback;
        Ok(())
    }

    /// Restarts every pass from black at the current size, `FIXED_SIZE`
    /// and literal-size passes included, as a freshly built player would
    /// start. For a caller that renders the same scene several times from
    /// scratch (`strobe-autocontrol`'s probes), since a resize no longer
    /// clears a pass whose size it does not change (D287). The old
    /// targets are freed before the new are made (C-16); on failure the
    /// player is as it was, restarted from black.
    pub fn restart(&mut self) -> Result<(), PlayerError> {
        self.rebuild_targets(self.render_size, self.frame_scale)
    }

    /// Replaces every pass target and the readback with fresh ones at
    /// `size`, **letting the old ones go first** (C-16): a 4K float feedback
    /// scene held twice its targets while the new ones were allocated, the
    /// peak that tips a small card over. If the new size cannot be had, the
    /// old size is built again (restarted from black, as the call would
    /// have left it), so the player stays usable; the error says the new
    /// size failed. When even that fails the passes keep their programs and
    /// no targets, so they draw nothing until a later rebuild or resize, of
    /// any size, finds the memory again. `old_scale` is the frame scale the
    /// old size was made at (D1240), the new one being in force already.
    fn rebuild_targets(&mut self, size: [i32; 2], old_scale: f32) -> Result<(), PlayerError> {
        let old_size = self.render_size;
        let had_readback = self.starved.unwrap_or(self.readback.is_some());
        let programs: Vec<_> = self.passes.iter().map(|p| Rc::clone(&p.program)).collect();
        // A frame half drawn is started over.
        self.slicing = None;
        // The big targets go now; the two final targets are small beside
        // them and are swapped on success.
        self.passes = Vec::new();
        self.readback = None;
        match self.build_targets(&programs, size, had_readback) {
            Ok((finals, passes, readback)) => {
                self.finals = finals;
                self.passes = passes;
                self.readback = readback;
                self.starved = None;
                Ok(())
            }
            Err(error) => {
                self.frame_scale = old_scale;
                match self.build_targets(&programs, old_size, had_readback) {
                    Ok((finals, passes, readback)) => {
                        self.finals = finals;
                        self.passes = passes;
                        self.readback = readback;
                        self.starved = None;
                    }
                    Err(_) => {
                        self.passes = self.without_targets(programs, old_size);
                        self.starved = Some(had_readback);
                    }
                }
                Err(error)
            }
        }
    }

    /// The passes with their programs and nothing to draw into.
    fn without_targets(
        &self,
        programs: Vec<Rc<Compiled>>,
        render_size: [i32; 2],
    ) -> Vec<PassState> {
        programs
            .into_iter()
            .map(|program| PassState {
                program,
                targets: Vec::new(),
                current: 0,
                size: render_size,
                mipmap: false,
                awaiting_adoption: false,
                owes_target: false,
            })
            .collect()
    }

    /// The finals, the pass targets and the readback for `size`, all
    /// restarted from black.
    fn build_targets(
        &self,
        programs: &[Rc<Compiled>],
        size: [i32; 2],
        readback: bool,
    ) -> Result<BuiltTargets, PlayerError> {
        let finals = self.new_finals(size)?;
        let passes = self.allocate_passes(programs.to_vec(), size, &[], &[])?;
        let readback = if readback {
            Some(FinalPassReader::new(&self.gl, size).map_err(PlayerError::Resource)?)
        } else {
            None
        };
        Ok((finals, passes, readback))
    }

    /// [`Self::resize`] then [`Self::restart`] in one allocation: every pass
    /// restarts from black at `render_size`, with each target made once
    /// (G-12) and the old ones freed first (C-16). The recovery path used to size every target, clear it, and
    /// then allocate them all again. On failure the player is as it was, restarted
    /// from black (see `rebuild_targets`).
    pub fn reallocate(&mut self, render_size: [i32; 2]) -> Result<(), PlayerError> {
        self.reallocate_at(render_size, self.frame_scale)
    }

    /// [`Self::reallocate`] with the scene's own frame at `scale`, as
    /// [`Self::resize_at`] takes it.
    pub fn reallocate_at(&mut self, render_size: [i32; 2], scale: f32) -> Result<(), PlayerError> {
        let requested = [render_size[0].max(1), render_size[1].max(1)];
        let before = self.frame_scale;
        self.frame_scale = self.usable_scale(scale);
        let size = self.final_size(requested);
        self.rebuild_targets(size, before)?;
        self.requested = requested;
        self.render_size = size;
        Ok(())
    }

    /// Lets every buffer pass's targets go, `FIXED_SIZE` and literal-size
    /// passes included, keeping the compiled programs and the images: for a
    /// scene parked where nothing draws it, whose next use starts from
    /// black anyway (a prerendered library scene, D542). [`Self::restart`]
    /// builds them again, and must be called before the next frame.
    ///
    /// Media chosen in place of the scene's own goes too (D1146): kept, a
    /// parked scene would hold a camera open with nothing showing it, keep
    /// its own copy of a chosen picture or sequence in video memory for every
    /// scene parked, and come back showing a choice since withdrawn. The host
    /// chooses again when it shows the scene ([`Self::choose_media`]).
    pub fn release_targets(&mut self) {
        self.slicing = None;
        if !self.media_is_scenes_own() {
            // Dropped before the scene's own is asked for: a replacement
            // waits for its first picture, and nothing polls a parked scene.
            self.media = Media::none();
            self.incoming = None;
            self.choose_media(None);
        }
        for pass in &mut self.passes {
            pass.targets = Vec::new();
            pass.current = 0;
        }
    }

    /// Which passes a [`Self::resize`] to `render_size` restarts from black,
    /// by index: every pass whose size changes, the final pass, and every
    /// pass one of those (the final pass aside) reads, transitively. A pass
    /// whose state feeds a restarted pass restarts with it, so the two stay
    /// consistent (D287): the `st_frame` behind a wiped Shadertoy buffer's
    /// `iFrame` is the case that matters (D91). A `KEEP_ON_RESIZE` pass
    /// whose size does not change is the exception (D495): a Shadertoy
    /// import's `st_clock`, so `iTime` runs on through a resize. Runs once
    /// per resize.
    fn passes_to_restart(&self, render_size: [i32; 2]) -> Vec<bool> {
        let last = self.def.final_pass();
        let extra = oversize_share(&self.def, render_size, texture_limit(&self.caps));
        let mut restart: Vec<bool> = self
            .def
            .passes
            .iter()
            .zip(&self.passes)
            .enumerate()
            .map(|(index, (pass, state))| {
                index == last || self.pass_size(pass, render_size, extra) != state.size
            })
            .collect();
        loop {
            let mut changed = false;
            for (index, state) in self.passes.iter().enumerate() {
                if index == last || !restart.get(index).copied().unwrap_or(false) {
                    continue;
                }
                for (source, _) in &state.program.samplers {
                    if let Source::Pass(read) = *source
                        && !self.def.passes.get(read).is_some_and(|p| p.keep_on_resize)
                        && let Some(flag) = restart.get_mut(read)
                        && !*flag
                    {
                        *flag = true;
                        changed = true;
                    }
                }
            }
            if !changed {
                return restart;
            }
        }
    }

    /// Whether what a frame draws depends on frames before it: a
    /// double-buffered or self-reading pass, a pass reading one at or after
    /// it in the order (so last frame's), or `syn_FinalPass`. A scene that
    /// does not (a function of time and audio alone) looks the same after
    /// two frames as after two hundred, so a thumbnail needs no run-up
    /// (G-15).
    pub fn reads_history(&self) -> bool {
        self.def.passes.iter().any(|pass| pass.double_buffer)
            || self.passes.iter().enumerate().any(|(index, state)| {
                state
                    .program
                    .samplers
                    .iter()
                    .any(|(source, _)| match source {
                        Source::FinalPass => true,
                        Source::Pass(read) => *read >= index,
                        Source::Media
                        | Source::Spectrum
                        | Source::LevelTrail
                        | Source::ShadertoyAudio
                        | Source::Image(_)
                        | Source::Cubemap(_) => false,
                    })
            })
    }

    /// The two finished-frame targets at `size`.
    fn new_finals(&self, size: [i32; 2]) -> Result<[Target; 2], PlayerError> {
        let res = |e: String| PlayerError::Resource(e);
        Ok([
            new_target(&self.gl, size, Format::Rgba8, Sampling::LINEAR_CLAMP).map_err(res)?,
            new_target(&self.gl, size, Format::Rgba8, Sampling::LINEAR_CLAMP).map_err(res)?,
        ])
    }

    /// A fresh final-pass readback at `size` when one is running, so a
    /// resize can build it before it changes anything.
    fn new_readback(&self, size: [i32; 2]) -> Result<Option<FinalPassReader>, PlayerError> {
        match self.readback {
            Some(_) => FinalPassReader::new(&self.gl, size)
                .map(Some)
                .map_err(PlayerError::Resource),
            None => Ok(None),
        }
    }

    /// Changes the render resolution **keeping what the scene has drawn**:
    /// every pass target and the finished frame are scaled into the new
    /// targets (a GPU blit, filtered, except for 32-bit float passes, which
    /// GL only copies nearest) instead of restarting from black.
    ///
    /// This is what lets a feedback scene warmed up at a small size arrive
    /// at full size with its trails in place (D153). A pass whose own size
    /// does not change (`FIXED_SIZE`, a literal size) is not touched at all:
    /// same textures, same contents, same current buffer (D287). Nothing is
    /// compiled; only textures are allocated. On failure the player is
    /// unchanged.
    pub fn resize_keeping(&mut self, render_size: [i32; 2]) -> Result<(), PlayerError> {
        self.resize_keeping_at(render_size, self.frame_scale)
    }

    /// [`Self::resize_keeping`] with the scene's own frame at `scale`, as
    /// [`Self::resize_at`] takes it.
    pub fn resize_keeping_at(
        &mut self,
        render_size: [i32; 2],
        scale: f32,
    ) -> Result<(), PlayerError> {
        let before = self.frame_scale;
        self.frame_scale = self.usable_scale(scale);
        let resized = self.keep_in_frame(render_size, before);
        if resized.is_err() {
            self.frame_scale = before;
        }
        resized
    }

    /// The work of [`Self::resize_keeping_at`]: the new scale is in force,
    /// `before` is the one the targets were made at.
    fn keep_in_frame(&mut self, render_size: [i32; 2], before: f32) -> Result<(), PlayerError> {
        if self.starved.is_some() {
            // There is nothing drawn to keep.
            return self.reallocate(render_size);
        }
        let requested = [render_size[0].max(1), render_size[1].max(1)];
        let render_size = self.final_size(requested);
        if render_size == self.render_size && before == self.frame_scale {
            // A pinned scene (D280) draws the same whatever it is asked.
            self.requested = requested;
            return Ok(());
        }
        let old_size = self.render_size;
        let finals = self.new_finals(render_size)?;
        let programs = self.passes.iter().map(|p| Rc::clone(&p.program)).collect();
        // Allocated against the new size without touching `self` yet.
        // Nothing restarts here (what changes size is blitted), so every
        // pass whose size is unchanged keeps its targets (D287).
        let mut passes = self.allocate_passes(programs, render_size, &self.passes, &[])?;
        let readback = self.new_readback(render_size)?;
        for (old, new) in self.finals.iter().zip(&finals) {
            self.gl
                .blit_between_filtered(&old.fbo, old_size, &new.fbo, render_size, true);
        }
        for (old, new) in self.passes.iter_mut().zip(passes.iter_mut()) {
            if new.awaiting_adoption {
                adopt_one(old, new);
                continue;
            }
            new.current = old.current;
            for (from, to) in old.targets.iter().zip(&new.targets) {
                let linear = from.texture.format() != Format::Rgba32f;
                self.gl
                    .blit_between_filtered(&from.fbo, old.size, &to.fbo, new.size, linear);
            }
            if new.mipmap
                && let Some(target) = new.targets.get(new.current)
            {
                self.gl.generate_mipmaps(&target.texture);
            }
        }
        self.slicing = None;
        self.render_size = render_size;
        self.requested = requested;
        self.finals = finals;
        self.passes = passes;
        self.readback = readback;
        Ok(())
    }

    /// Starts the asynchronous readback behind `textureFinalPass`: from the
    /// next [`Self::render`] on, each frame's final pass is downsampled to
    /// 64x36 and read into a ring of pixel-pack buffers (see
    /// [`crate::readback`]). Allocates at once and costs a few small blits
    /// and one fence per frame; leave it off for scenes whose script never
    /// calls `textureFinalPass`. Safe to call twice.
    pub fn enable_final_pass_readback(&mut self) -> Result<(), PlayerError> {
        if self.readback.is_none() {
            self.readback = Some(
                FinalPassReader::new(&self.gl, self.render_size).map_err(PlayerError::Resource)?,
            );
        }
        Ok(())
    }

    /// The newest final-pass downsample that has arrived: 64x36 RGB8, rows
    /// from the bottom up, from two frames before the frame last rendered.
    /// `None` when the readback is off or its first read has not landed.
    pub fn final_pass_pixels(&self) -> Option<&[u8]> {
        self.readback.as_ref().and_then(FinalPassReader::pixels)
    }

    /// Reads abandoned because the GPU was slow, or 0 with the readback off.
    pub fn final_pass_dropped(&self) -> u64 {
        self.readback.as_ref().map_or(0, FinalPassReader::dropped)
    }

    /// Uploads this frame's audio texels to `syn_Spectrum` and
    /// `syn_LevelTrail`, for whichever of them a pass actually samples.
    ///
    /// Call once per frame before [`Self::render`]. After the first call at
    /// a given width it allocates nothing: texels are quantised to 8 bits
    /// into staging buffers kept between frames, then sent with the same
    /// upload wrapper as every other texture (a 1D texture on desktop GL, a
    /// one-texel-high 2D texture on GLES, as the shader declares them).
    pub fn upload_audio(&mut self, audio: &AudioTextures<'_>) {
        let result = self
            .upload_one(0, audio.spectrum)
            .and_then(|()| self.upload_one(1, audio.level_trail))
            .and_then(|()| self.upload_shadertoy(audio.spectrum, audio.shadertoy));
        if let Err(error) = result
            && !self.audio.failed
        {
            self.audio.failed = true;
            log::warn!("audio texture upload failed (reported once): {error}");
        }
    }

    fn upload_one(&mut self, which: usize, texels: &[[f32; 4]]) -> Result<(), String> {
        if !self.audio.wanted.get(which).copied().unwrap_or(false) || texels.is_empty() {
            return Ok(());
        }
        let width = i32::try_from(texels.len()).map_err(|e| e.to_string())?;
        let texture = if which == 0 {
            &mut self.spectrum
        } else {
            &mut self.level_trail
        };
        if texture.width() != width {
            *texture = audio_texture(&self.gl, &self.caps, width)?;
        }
        let Some(staging) = self.audio.staging.get_mut(which) else {
            return Ok(());
        };
        staging.resize(texels.len() * 4, 0);
        let (packed, _) = staging.as_chunks_mut::<4>();
        for (bytes, texel) in packed.iter_mut().zip(texels) {
            for (byte, value) in bytes.iter_mut().zip(texel) {
                *byte = quantise(*value);
            }
        }
        self.gl.upload(texture, staging)
    }

    /// Uploads the 512x2 Shadertoy audio texture, when a pass samples it.
    ///
    /// Row 0 is the spectrum and row 1 the waveform, as on Shadertoy. When
    /// the host supplies the browser-matched bytes (`exact`, from the audio
    /// crate's `AudioFrame::shadertoy`, already on the browser analyser's
    /// decibel window and temporally smoothed) they are uploaded as they
    /// are, with no per-frame work beyond the copy GL makes (D93, D112).
    ///
    /// Without them both rows are resampled (linearly) from the spectrum
    /// texture's `r` (raw FFT) and `a` (waveform) channels, which the audio
    /// crate documents in `AudioFrame::spectrum`. The raw channel spans
    /// -100 dB to -20 dB where the browser's analyser, and so Shadertoy's
    /// texture, spans -100 dB to -30 dB with a 6 dB lower scale;
    /// [`shadertoy_level`] converts. That path has none of the analyser's
    /// smoothing, which is why a host with the exact bytes should pass them.
    fn upload_shadertoy(
        &mut self,
        spectrum: &[[f32; 4]],
        exact: Option<&[u8]>,
    ) -> Result<(), String> {
        if !self.audio.wanted.get(2).copied().unwrap_or(false) {
            return Ok(());
        }
        if let Some(bytes) = exact.filter(|bytes| bytes.len() == SHADERTOY_AUDIO_WIDTH * 2) {
            return self.gl.upload(&self.shadertoy_audio, bytes);
        }
        if spectrum.is_empty() {
            return Ok(());
        }
        let Some(staging) = self.audio.staging.get_mut(2) else {
            return Ok(());
        };
        staging.resize(SHADERTOY_AUDIO_WIDTH * 2, 0);
        let (spectrum_row, wave_row) = staging.split_at_mut(SHADERTOY_AUDIO_WIDTH);
        for (i, byte) in spectrum_row.iter_mut().enumerate() {
            *byte = quantise(shadertoy_level(resample(spectrum, i, 0)));
        }
        for (i, byte) in wave_row.iter_mut().enumerate() {
            *byte = quantise(resample(spectrum, i, 3));
        }
        self.gl.upload(&self.shadertoy_audio, staging)
    }

    fn allocate_passes(
        &self,
        programs: Vec<Rc<Compiled>>,
        render_size: [i32; 2],
        previous: &[PassState],
        restart: &[bool],
    ) -> Result<Vec<PassState>, PlayerError> {
        let mut passes = Vec::with_capacity(programs.len());
        for (index, program) in programs.into_iter().enumerate().take(self.def.passes.len()) {
            passes.push(self.allocate_pass(
                index,
                program,
                render_size,
                previous,
                restart,
                Making::Whole,
            )?);
        }
        Ok(passes)
    }

    /// One pass's state: its targets allocated and cleared, or adopted from
    /// `previous` at a resize. As a step only the first of two, the rest by
    /// [`Self::allocate_owed`]: the units a build in steps takes (D1117,
    /// D1177).
    fn allocate_pass(
        &self,
        index: usize,
        program: Rc<Compiled>,
        render_size: [i32; 2],
        previous: &[PassState],
        restart: &[bool],
        making: Making,
    ) -> Result<PassState, PlayerError> {
        let last = self.def.final_pass();
        let Some(pass) = self.def.passes.get(index) else {
            return Err(PlayerError::Resource(format!(
                "the scene has no pass {index}"
            )));
        };
        if index == last {
            return Ok(PassState {
                program,
                targets: Vec::new(),
                current: 0,
                size: render_size,
                mipmap: false,
                awaiting_adoption: false,
                owes_target: false,
            });
        }
        // A probe build (D1119) makes every target one texel: the format,
        // filter and buffering are what the driver specialises a program for,
        // and the targets are rebuilt at their real size before the scene is
        // shown (`reallocate`).
        let size = if matches!(making, Making::Step { probe: true }) {
            [1, 1]
        } else {
            let extra = oversize_share(&self.def, render_size, texture_limit(&self.caps));
            if extra < 1.0 && index == 0 {
                log::warn!(
                    "{}: passes larger than the picture would take more than {} MiB of video \
                     memory at {}x{}, so they are made smaller",
                    self.def.title,
                    MAX_FIXED_TARGET_BYTES >> 20,
                    render_size[0],
                    render_size[1]
                );
            }
            self.pass_size(pass, render_size, extra)
        };
        // A pass the resize leaves at the same size keeps its texture,
        // framebuffer and contents (D287): a one-texel clock pass or a
        // literal-size data pass must not restart on every probe. Unless
        // `restart` says it must, because a restarted pass reads it.
        if !restart.get(index).copied().unwrap_or(false)
            && previous
                .get(index)
                .is_some_and(|old| old.size == size && !old.targets.is_empty())
        {
            return Ok(PassState {
                program,
                targets: Vec::new(),
                current: 0,
                size,
                mipmap: pass.filter == Filter::Mipmap,
                awaiting_adoption: true,
                owes_target: false,
            });
        }
        let format = target_format(&self.def, index, &self.caps, self.options.float_precision);
        let sampling = sampling_for(pass.wrap, pass.filter);
        // A pass whose program samples its own target reads what it is
        // writing, which GL leaves undefined: NVIDIA returns the previous
        // frame, D3D11 under ANGLE returns zeros (TORNADO T7). Double
        // buffering gives every driver NVIDIA's answer, which is also
        // what DOUBLE_BUFFER means (D203). The sampler list is the
        // linked program's active samplers, so a pass that only names
        // its target on a branch the driver removed is not affected.
        let reads_itself = program
            .samplers
            .iter()
            .any(|(source, _)| *source == Source::Pass(index));
        if reads_itself && !pass.double_buffer {
            log::info!(
                "pass {} samples its own output; double-buffered so it reads the previous \
                 frame on every driver (D203)",
                pass.target.as_deref().unwrap_or("?")
            );
        }
        let count = if pass.double_buffer || reads_itself {
            2
        } else {
            1
        };
        let now = match making {
            Making::Whole => count,
            Making::Step { .. } => 1,
        };
        let targets = (0..now)
            .map(|_| new_target(&self.gl, size, format, sampling))
            .collect::<Result<Vec<_>, _>>()
            .map_err(PlayerError::Resource)?;
        Ok(PassState {
            program,
            targets,
            current: 0,
            size,
            mipmap: pass.filter == Filter::Mipmap,
            awaiting_adoption: false,
            owes_target: now < count,
        })
    }

    /// Whether the pass allocated last still lacks its second target.
    fn owes_target(&self) -> bool {
        self.passes.last().is_some_and(|pass| pass.owes_target)
    }

    /// Makes that second target, like the first.
    fn allocate_owed(&mut self) -> Result<(), PlayerError> {
        let index = self.passes.len().saturating_sub(1);
        if let (Some(state), Some(pass)) = (self.passes.last_mut(), self.def.passes.get(index))
            && let Some(first) = state.targets.first()
        {
            let sampling = sampling_for(pass.wrap, pass.filter);
            let second = new_target(&self.gl, state.size, first.texture.format(), sampling)
                .map_err(PlayerError::Resource)?;
            state.targets.push(second);
            state.owes_target = false;
        }
        Ok(())
    }

    /// Renders every pass for one frame.
    pub fn render(&mut self, inputs: &FrameInputs<'_>) {
        self.draw(inputs, false);
    }

    /// A frame that shades one pixel per pass whatever the pass's size, and
    /// builds no mip levels: for priming a scene behind a show (D1097). The
    /// driver still specialises each program for its target, which is what
    /// a prime is for, but a pass with a literal 1920x1080 size costs a
    /// pixel, not a frame of GPU time the playing scene's next frame would
    /// wait for. What the targets hold afterwards is not a picture: the
    /// caller releases them ([`Self::release_targets`]) before the scene
    /// is shown.
    pub fn render_probe(&mut self, inputs: &FrameInputs<'_>) {
        self.draw(inputs, true);
    }

    /// Draws on with one frame, as much of it as `pacer` grants this step,
    /// and `true` once it is finished; the first call after a finished frame
    /// starts the next. The caller passes the same `inputs` until then. The
    /// frame is bit for bit the one [`Self::render`] draws, each pass under
    /// a scissor box that moves over it, so work behind a playing scene never
    /// queues more than the show has room for, whatever size the scene's
    /// passes are (D1177). What the player shows ([`Self::output_texture`])
    /// is the last finished frame. [`Self::render`] or a resize in between
    /// drops the half-drawn frame.
    pub fn render_slices(&mut self, inputs: &FrameInputs<'_>, pacer: &mut Pacer) -> bool {
        let mut at = match self.slicing.take() {
            Some(at) => at,
            None => {
                self.poll_media();
                Slicing::default()
            }
        };
        let gl = self.gl.clone();
        gl.plain_state();
        gl.bind_vertex_array(&self.vao);
        let area = |[width, height]: [i32; 2]| width.max(0) as u64 * height.max(0) as u64;
        let mut out_of_budget = false;
        while at.pass < self.passes.len() && !out_of_budget {
            let (draws, mips) = Pacer::units_of(at.pass);
            tell_pass(u32::try_from(at.pass).ok());
            if !at.mips {
                let Some(size) = self.bind_pass(&gl, at.pass, inputs) else {
                    at = Slicing {
                        pass: at.pass + 1,
                        ..Slicing::default()
                    };
                    continue;
                };
                let [width, height] = size;
                let total = area(size);
                while at.at[1] < height {
                    let left = total
                        - (area([width, at.at[1]]) + area([at.at[0], (height - at.at[1]).min(8)]));
                    let granted = pacer.grant(draws, left, total);
                    if granted == 0 {
                        out_of_budget = true;
                        break;
                    }
                    let slice = next_box(size, at.at, granted);
                    let [x, y, w, h] = slice;
                    gl.scissor_to(slice);
                    gl.draw_fullscreen_triangle();
                    at.at = if x + w >= width {
                        [0, y + h]
                    } else {
                        [x + w, y]
                    };
                    pacer.drew(draws, area([w, h]), at.at[1] >= height);
                }
                self.unbind_pass(&gl, at.pass);
                if out_of_budget {
                    break;
                }
                at.mips = true;
            }
            if self
                .passes
                .get(at.pass)
                .is_some_and(|pass| pass.mipmap && !pass.targets.is_empty())
            {
                // Built whole or not at all: a step that already holds work
                // leaves them to the next.
                let total = self.passes.get(at.pass).map_or(0, |pass| area(pass.size));
                if pacer.holds_work() && pacer.grant(mips, total, total) < total {
                    out_of_budget = true;
                    break;
                }
                pacer.drew(mips, total, true);
            }
            self.pass_drawn(&gl, at.pass, true);
            at = Slicing {
                pass: at.pass + 1,
                ..Slicing::default()
            };
        }
        tell_pass(None);
        gl.plain_state();
        if out_of_budget {
            gl.bind_framebuffer(None);
            self.slicing = Some(at);
            return false;
        }
        self.frame_drawn(&gl);
        true
    }

    /// Whether a frame begun by [`Self::render_slices`] is not finished.
    pub fn mid_frame(&self) -> bool {
        self.slicing.is_some()
    }

    /// The number of passes, the final one included: what a [`Pacer`] for
    /// this player is made for.
    pub fn pass_count(&self) -> usize {
        self.passes.len()
    }

    fn draw(&mut self, inputs: &FrameInputs<'_>, probe: bool) {
        self.slicing = None;
        self.poll_media();
        let gl = self.gl.clone();
        gl.plain_state();
        if probe {
            gl.scissor_to_one_pixel();
        }
        gl.bind_vertex_array(&self.vao);
        for index in 0..self.passes.len() {
            tell_pass(u32::try_from(index).ok());
            if self.bind_pass(&gl, index, inputs).is_none() {
                continue;
            }
            gl.draw_fullscreen_triangle();
            self.unbind_pass(&gl, index);
            self.pass_drawn(&gl, index, !probe);
        }
        tell_pass(None);
        if probe {
            gl.plain_state();
        }
        self.frame_drawn(&gl);
    }

    /// Binds what pass `index` draws with: its target, program, uniforms and
    /// textures. Its size, or `None` when it has no target to draw into.
    fn bind_pass(&self, gl: &Gl, index: usize, inputs: &FrameInputs<'_>) -> Option<[i32; 2]> {
        let pass = self.passes.get(index)?;
        let (write_fbo, size) = if index + 1 == self.passes.len() {
            let write = 1 - self.final_current;
            (&self.finals[write].fbo, self.render_size)
        } else {
            let write = if pass.targets.len() == 2 {
                1 - pass.current
            } else {
                0
            };
            (&pass.targets.get(write)?.fbo, pass.size)
        };
        gl.bind_framebuffer(Some(write_fbo));
        gl.viewport(size[0], size[1]);

        let program = &pass.program;
        gl.use_program(&program.program);
        self.set_uniforms(gl, program, index, size, inputs);
        for (source, unit) in &program.samplers {
            let texture = self.sampler_texture(*source, inputs.time);
            gl.bind_unit(*unit, texture);
        }
        for (unit, j, k) in &program.alias_units {
            if let Some(sampler) = self.alias_samplers.get(*j).and_then(|row| row.get(*k)) {
                gl.bind_sampler(*unit, sampler);
            }
        }
        Some(size)
    }

    /// Takes the pass's sampler objects off their units again.
    fn unbind_pass(&self, gl: &Gl, index: usize) {
        if let Some(pass) = self.passes.get(index) {
            for (unit, _, _) in &pass.program.alias_units {
                gl.unbind_sampler(*unit);
            }
        }
    }

    /// Pass `index` is drawn from edge to edge: what it wrote is what is
    /// read from here, with its mip levels when `mips`.
    fn pass_drawn(&mut self, gl: &Gl, index: usize, mips: bool) {
        let last = index + 1 == self.passes.len();
        // ANGLE over Vulkan can let the next pass sample this one's
        // target before the draw has landed (D1065).
        if self.caps.flush_between_passes && !last {
            gl.flush();
        }
        if last {
            self.final_current = 1 - self.final_current;
        } else if let Some(pass) = self.passes.get_mut(index) {
            if pass.targets.len() == 2 {
                pass.current = 1 - pass.current;
            }
            if pass.mipmap
                && mips
                && let Some(target) = pass.targets.get(pass.current)
            {
                gl.generate_mipmaps(&target.texture);
            }
        }
    }

    /// The frame is finished.
    fn frame_drawn(&mut self, gl: &Gl) {
        gl.bind_framebuffer(None);
        if let Some(readback) = self.readback.as_mut() {
            readback.capture(&self.finals[self.final_current].fbo);
        }
    }

    fn set_uniforms(
        &self,
        gl: &Gl,
        program: &Compiled,
        index: usize,
        size: [i32; 2],
        inputs: &FrameInputs<'_>,
    ) {
        if let Some(loc) = &program.rendersize {
            gl.uniform_vec2(loc, [size[0] as f32, size[1] as f32]);
        }
        if let Some(loc) = &program.time {
            gl.uniform_f32(loc, inputs.time);
        }
        if let Some(loc) = &program.framecount {
            gl.uniform_f32(loc, inputs.frame as f32);
        }
        if let Some(loc) = &program.date {
            gl.uniform_vec4(loc, self.date.unwrap_or_else(wall_clock_date));
        }
        self.set_view_uniforms(gl, program, size);
        if let Some(loc) = &program.fit_or_fill {
            gl.uniform_f32(loc, f32::from(u8::from(self.fill)));
        }
        if let Some(loc) = &program.import_clock {
            let value = self.import_clock.map_or([0.0, 0.0], |time| [time, 1.0]);
            gl.uniform_vec2(loc, value);
        }
        if let Some(loc) = &program.sample_rate {
            gl.uniform_f32(loc, self.sample_rate);
        }
        if let Some(loc) = &program.passindex {
            gl.uniform_i32(loc, index as i32);
        }
        let [mouse, click, muv, muvc] = &program.mouse;
        if let Some(loc) = mouse {
            gl.uniform_vec4(loc, inputs.mouse.mouse);
        }
        if let Some(loc) = click {
            gl.uniform_vec3(loc, inputs.mouse.click);
        }
        if let Some(loc) = muv {
            gl.uniform_vec2(loc, inputs.mouse.muv);
        }
        if let Some(loc) = muvc {
            gl.uniform_vec2(loc, inputs.mouse.muvc);
        }
        if let Some(loc) = &program.media_type {
            gl.uniform_f32(loc, self.media.media_type());
        }
        for (loc, value) in program.audio.iter().zip(inputs.audio) {
            if let Some(loc) = loc {
                gl.uniform_f32(loc, *value);
            }
        }
        for (loc, (_, value)) in program.controls.iter().zip(inputs.controls.uniforms()) {
            let Some(loc) = loc else {
                continue;
            };
            match value {
                UniformValue::Float(x) => gl.uniform_f32(loc, x),
                UniformValue::Vec2(v) => gl.uniform_vec2(loc, v),
                UniformValue::Vec3(v) => gl.uniform_vec3(loc, v),
            }
        }
        for (loc, value) in program.transitions.iter().zip(inputs.transitions) {
            if let Some(loc) = loc {
                gl.uniform_f32(loc, *value);
            }
        }
        for ((loc, ty), value) in program.extras.iter().zip(&self.extra_values) {
            let Some(loc) = loc else {
                continue;
            };
            let [x, y, z, w] = *value;
            match ty {
                ExtraType::Float => gl.uniform_f32(loc, x),
                ExtraType::Vec2 => gl.uniform_vec2(loc, [x, y]),
                ExtraType::Vec3 => gl.uniform_vec3(loc, [x, y, z]),
                ExtraType::Vec4 => gl.uniform_vec4(loc, [x, y, z, w]),
            }
        }
    }

    fn sampler_texture(&self, source: Source, time: f32) -> &Texture {
        match source {
            Source::FinalPass => &self.finals[self.final_current].texture,
            Source::Media => self.media.current(time).unwrap_or(&self.black),
            Source::Cubemap(i) => self
                .cubemaps
                .get(i)
                .and_then(Option::as_ref)
                .unwrap_or(&self.black_cube),
            Source::Spectrum => &self.spectrum,
            Source::LevelTrail => &self.level_trail,
            Source::ShadertoyAudio => &self.shadertoy_audio,
            Source::Image(i) => self.images.get(i).unwrap_or(&self.black),
            Source::Pass(j) => self
                .passes
                .get(j)
                .and_then(|pass| pass.targets.get(pass.current))
                .map_or(&self.black, |target| &target.texture),
        }
    }

    /// The finished frame's framebuffer and size.
    fn output(&self) -> &Target {
        &self.finals[self.final_current]
    }

    /// The finished frame's texture, e.g. for a UI preview.
    pub fn output_texture(&self) -> &Texture {
        &self.output().texture
    }

    /// Draws the finished frame into the default framebuffer, letterboxed
    /// to `window` pixels.
    pub fn present(&self, window: [i32; 2]) {
        let [w, h] = self.render_size;
        let scale = (window[0] as f32 / w as f32).min(window[1] as f32 / h as f32);
        let (dw, dh) = ((w as f32 * scale) as i32, (h as f32 * scale) as i32);
        let (x, y) = ((window[0] - dw) / 2, (window[1] - dh) / 2);
        self.gl.bind_framebuffer(None);
        self.gl.viewport(window[0], window[1]);
        self.gl.clear([0.0, 0.0, 0.0, 1.0]);
        self.gl
            .blit_to_default(&self.output().fbo, self.render_size, [x, y, x + dw, y + dh]);
    }

    /// Starts reading the finished frame back without waiting for the GPU:
    /// poll the answer once a frame (D1177). For a picture taken while a
    /// scene plays, where [`Self::read_output`] would wait for every frame
    /// queued before it.
    pub fn start_reading_output(&self) -> Result<PictureRead, String> {
        PictureRead::start(&self.gl, &self.output().fbo, self.render_size)
    }

    /// Reads the finished frame back as RGBA8, top row first.
    pub fn read_output(&self) -> Vec<u8> {
        let [w, h] = self.render_size;
        let bottom_up = self.gl.read_rgba8(&self.output().fbo, w, h);
        let row = (w.max(0) as usize) * 4;
        let mut top_down = Vec::with_capacity(bottom_up.len());
        for chunk in bottom_up.chunks_exact(row.max(1)).rev() {
            top_down.extend_from_slice(chunk);
        }
        top_down
    }
}

/// Moves the targets of every pass a resize left at the same size from the
/// old passes into the new ones ([`PassState::awaiting_adoption`]).
fn adopt_unchanged(old: &mut [PassState], new: &mut [PassState]) {
    for (old, new) in old.iter_mut().zip(new.iter_mut()) {
        if new.awaiting_adoption {
            adopt_one(old, new);
        }
    }
}

/// Hands `old`'s targets and current buffer to `new` (D287). A move, so
/// nothing is allocated, copied or cleared.
fn adopt_one(old: &mut PassState, new: &mut PassState) {
    new.targets = std::mem::take(&mut old.targets);
    new.current = old.current;
    new.awaiting_adoption = false;
}

/// A pass's size at `render_size`. A FIXED_SIZE pass keeps its own grid
/// (D191); every other pass follows the render size, and so the render
/// scale (D11), up to `max_edge` (`GL_MAX_TEXTURE_SIZE`) a side, as the
/// host clamps the render size itself (D410). [`check_absolute_sizes`] has
/// refused a fixed size past it at load. Not for the final pass, which is
/// the render size.
///
/// `extra` is the share, 0 to 1, a pass larger than the render size gets of
/// what it asks beyond it ([`oversize_share`]); 1 is all of it.
fn pass_size(pass: &PassDef, render_size: [i32; 2], max_edge: i32, extra: f32) -> [i32; 2] {
    let edge = |render: i32, scale: f32| {
        let scale = if scale > 1.0 && extra < 1.0 {
            // From the clamped size, so that every share changes the result.
            let most = scale.min(max_edge as f32 / render.max(1) as f32).max(1.0);
            1.0 + (most - 1.0) * extra
        } else {
            scale
        };
        ((render as f32 * scale).round() as i32).clamp(1, max_edge)
    };
    pass.fixed.unwrap_or([
        edge(render_size[0], pass.scale[0]),
        edge(render_size[1], pass.scale[1]),
    ])
}

/// The largest texture side the context allows, from [`Caps`] (never asked
/// of the driver here). A context that reported no positive limit is taken
/// to have none, rather than one of a pixel.
fn texture_limit(caps: &Caps) -> i32 {
    match caps.info.max_texture_size {
        limit if limit > 0 => limit,
        _ => i32::MAX,
    }
}

/// The bytes of video memory `pass` takes at `[width, height]`, at the worst
/// it can be stored as: RGBA32F when it asks for full precision, RGBA16F for
/// other floats, and two targets when it is double buffered (C-16).
fn pass_bytes(pass: &PassDef, [width, height]: [i32; 2]) -> u64 {
    let texel: u64 = match (pass.float, pass.full_precision) {
        (false, _) => 4,
        (true, false) => 8,
        (true, true) => 16,
    };
    let buffers: u64 = if pass.double_buffer { 2 } else { 1 };
    (width.max(0) as u64)
        .saturating_mul(height.max(0) as u64)
        .saturating_mul(texel * buffers)
}

/// How much of what they ask beyond the render size the passes larger than
/// it get (`$WIDTH*4`), 0 to 1, so that they and the passes of absolute size
/// take no more than [`MAX_FIXED_TARGET_BYTES`] together (D1158). 1 for every
/// scene that fits. A pass no larger than the render size is not counted:
/// what it takes is the output's size, not the scene's doing. Runs when
/// targets are allocated, never in a frame.
fn oversize_share(def: &SceneDef, render_size: [i32; 2], max_edge: i32) -> f32 {
    /// Halvings of the search: to within a thousandth.
    const STEPS: u32 = 10;
    let oversized =
        |pass: &PassDef| pass.fixed.is_none() && pass.scale.iter().any(|scale| *scale > 1.0);
    if !def.passes.iter().any(oversized) {
        return 1.0;
    }
    let fits = |share: f32| {
        def.passes
            .iter()
            .filter(|pass| pass.fixed.is_some() || oversized(pass))
            .map(|pass| pass_bytes(pass, pass_size(pass, render_size, max_edge, share)))
            .fold(0_u64, u64::saturating_add)
            <= MAX_FIXED_TARGET_BYTES
    };
    if fits(1.0) {
        return 1.0;
    }
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..STEPS {
        let middle = (low + high) / 2.0;
        if fits(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

/// The least fraction of its own size a scene's frame is drawn at (D1240):
/// low enough for any host's render scale, and never no pixels.
const MIN_FRAME_SCALE: f32 = 0.05;

/// The most passes a scene may have: each is a program of its own.
const MAX_PASSES: usize = 64;

/// The most video memory a scene's absolute-size passes, and those larger
/// than the picture ([`oversize_share`], D1158), may take together (C-16): half of what a 2 GB laptop can spare.
const MAX_FIXED_TARGET_BYTES: u64 = 1 << 30;

/// Refuses a scene with a pass of absolute size (a literal size, D194, or
/// `FIXED_SIZE`, D191) larger than `max_edge` (`GL_MAX_TEXTURE_SIZE`, from
/// [`Caps`]) on either side, naming the pass, its size and the limit. GL
/// would refuse the texture, and the error would come back as a framebuffer
/// status naming neither. Such a pass cannot shrink to fit: its size is the
/// one the shader was written against. Checked once, before anything is
/// allocated (D410).
fn check_absolute_sizes(def: &SceneDef, max_edge: i32) -> Result<(), PlayerError> {
    if def.passes.len() > MAX_PASSES {
        return Err(PlayerError::Resource(format!(
            "the scene has {} passes, more than the {MAX_PASSES} a program each can be built for",
            def.passes.len()
        )));
    }
    let mut bytes: u64 = 0;
    for (index, pass) in def.passes.iter().enumerate() {
        let Some([width, height]) = pass.fixed else {
            continue;
        };
        bytes = bytes.saturating_add(pass_bytes(pass, [width, height]));
        if bytes > MAX_FIXED_TARGET_BYTES {
            return Err(PlayerError::Resource(format!(
                "pass {index} (`{}`) takes the fixed-size passes past {} MiB of video memory \
                 ({width}x{height} here); give it a smaller WIDTH and HEIGHT, or a \
                 $WIDTH/$HEIGHT expression, which follows the output",
                pass.target.as_deref().unwrap_or("unnamed"),
                MAX_FIXED_TARGET_BYTES >> 20
            )));
        }
        if width > max_edge || height > max_edge {
            return Err(PlayerError::Resource(format!(
                "pass {index} (`{}`) is {width}x{height} pixels, larger than this GPU's texture \
                 limit of {max_edge} pixels a side; give it a smaller WIDTH and HEIGHT, or a \
                 $WIDTH/$HEIGHT expression, which follows the output",
                pass.target.as_deref().unwrap_or("unnamed")
            )));
        }
    }
    Ok(())
}

/// The final pass's size for a `requested` render size: the scene's pinned
/// size when it has one (D280), so `ivec2(_xy)` in the final pass addresses
/// a root-sized literal pass texel for texel. Every relative pass follows
/// it, so a pinned scene renders at its own design size throughout.
fn final_size(pinned: Option<[i32; 2]>, requested: [i32; 2]) -> [i32; 2] {
    pinned.map_or(requested, |[w, h]| [w.max(1), h.max(1)])
}

/// Writes one pass's assembled fragment shader to the folder named by
/// `STROBE_DUMP_GLSL`, when it is set, as `<title>.<dialect>.pass<N>.frag`.
/// Debugging only: it runs at scene load, never per frame, and a failed
/// write is logged and otherwise ignored.
fn dump_fragment(title: &str, dialect: assemble::Dialect, pass: usize, source: &str) {
    const ENV: &str = "STROBE_DUMP_GLSL";
    let Some(dir) = std::env::var_os(ENV) else {
        return;
    };
    let label = match dialect {
        assemble::Dialect::Glsl330 => "glsl330",
        assemble::Dialect::Glsl410 => "glsl410",
        assemble::Dialect::Es300 => "es300",
    };
    let stem: String = title
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let dir = Path::new(&dir);
    let path = dir.join(format!("{stem}.{label}.pass{pass}.frag"));
    let written = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, source));
    match written {
        Ok(()) => log::info!("{ENV}: wrote {}", path.display()),
        Err(error) => log::warn!("{ENV}: could not write {}: {error}", path.display()),
    }
}

/// One pass's fragment shader: what the driver compiles, and what the user
/// wrote, for error messages.
#[derive(Clone, Copy)]
struct Fragment<'a> {
    /// The assembled shader.
    source: &'a str,
    /// The pass's code as the scene holds it (includes expanded).
    user_code: &'a str,
    /// The file it came from, relative to the scene folder.
    file: &'a str,
}

/// The finals, the pass targets and the readback a rebuild makes.
type BuiltTargets = ([Target; 2], Vec<PassState>, Option<FinalPassReader>);

/// How many bytes of pictures a host sends to the GPU in one frame while a
/// scene loads (G-10): 1 MiB, so a 4096-square picture and its mip chain go
/// up in about a hundred frames instead of one stall. On the RX 580 an 8 MiB
/// band cost up to 38 ms and the one `glGenerateMipmap` 60 to 90 ms; at 1 MiB
/// with the mips cut on the decoding thread no frame took over 15 ms.
pub const PICTURE_UPLOAD_BUDGET: usize = 1 << 20;

/// A scene whose programs the driver is still compiling (D555), from
/// [`ScenePlayer::begin`]. Holds everything the build needs to finish;
/// dropped, it frees what it made.
pub struct PendingPlayer {
    scene: SceneFolder,
    def: SceneDef,
    requested: [i32; 2],
    pinned: Option<[i32; 2]>,
    frame: Option<[i32; 2]>,
    render_size: [i32; 2],
    options: Options,
    extras: Vec<(String, ExtraType)>,
    vertex: Option<crate::gl::Shader>,
    /// The vertex stage's source, for programs looked up later.
    vertex_source: Rc<str>,
    /// One per distinct program: one per pass, or one shared.
    started: Vec<Started>,
    /// Which of `started` each pass runs.
    pass_program: Vec<usize>,
    /// The scene's pictures, being read and decoded on a thread of their
    /// own (G-10); `None` where threads are not to be had, and the decode
    /// then happens in `finish`.
    pictures: Option<std::thread::JoinHandle<Pictures>>,
    /// The pictures once decoded, going up to the GPU in bands under
    /// [`PendingPlayer::stage_pictures`]'s budget.
    staged: Option<Staged>,
    /// What each staging call did and how long it took, kept while a host
    /// asked for it ([`PendingPlayer::trace_staging`]): for a bench to say
    /// which step a long frame was.
    trace: Option<Vec<StageEvent>>,
    /// What [`PendingPlayer::advance`] has built so far.
    assembly: Assembly,
    /// Build every pass target one texel in size ([`Self::probe_sizes`]).
    probe_sizes: bool,
    /// A program of it was not in the cache.
    made_new: bool,
    /// Since when it is built; `None` in a browser, which has no clock here.
    clock: Option<Clock>,
    /// What [`Self::ready_to_draw`] found wrong, for the next step to tell.
    failed: Option<PlayerError>,
    /// How long the driver has gone without finishing a program.
    silence: crate::silence::Silence,
}

/// A build in steps, between calls (D1117). Dropped with the pending
/// player, it frees everything it made.
#[derive(Default)]
struct Assembly {
    /// The programs finished so far, in the order of `started`.
    finished: Vec<Rc<Compiled>>,
    /// The player without its pass targets, then growing them one pass at
    /// a time.
    player: Option<Box<ScenePlayer>>,
    /// Each pass's program, once the player is made.
    programs: Vec<Rc<Compiled>>,
    lap: Option<Lap>,
}

/// One step of [`PendingPlayer::stage_pictures`], for the trace.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StageEvent {
    /// `"join"` (taking the decoded pictures), `"alloc"` (the texture's
    /// storage) or `"band"` (rows sent).
    pub what: &'static str,
    /// The mip level (0 for the others).
    pub level: u32,
    /// Rows sent (0 for the others).
    pub rows: u32,
    /// Bytes sent (0 for the others).
    pub bytes: usize,
    /// Wall time of the step's GL calls, in microseconds.
    pub micros: u64,
}

/// Microseconds since `from`, or 0 when there was no clock to read: the
/// staging trace reads the clock only while it is on, and a browser has none
/// (the standard clock panics on wasm32).
fn micros_since(from: Option<std::time::Instant>) -> u64 {
    from.map_or(0, |at| at.elapsed().as_micros() as u64)
}

/// What [`next_band`] says to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Band {
    /// Send `rows` rows of `level` from row `first`.
    Send { level: u32, first: u32, rows: u32 },
    /// The budget is spent; the picture is not done.
    OutOfBudget,
    /// Every level is sent.
    Done,
}

/// The next band of a picture whose levels are `dims(0)`, `dims(1)`, ...
/// (`None` past the last), given the level and rows already sent and the
/// bytes `left` this frame. Moves `level` on past a finished one. A band is
/// as many whole rows as fit in `left`, and at least one, so a frame sends
/// at most its budget plus less than one row (G-10).
fn next_band(
    level: &mut u32,
    rows_done: &mut u32,
    left: usize,
    dims: impl Fn(u32) -> Option<(u32, u32)>,
) -> Band {
    loop {
        let Some((width, height)) = dims(*level) else {
            return Band::Done;
        };
        if *rows_done >= height {
            *level += 1;
            *rows_done = 0;
            continue;
        }
        if left == 0 {
            return Band::OutOfBudget;
        }
        let row_bytes = (width as usize * 4).max(1);
        let rows = ((left / row_bytes).max(1) as u32).min(height - *rows_done);
        return Band::Send {
            level: *level,
            first: *rows_done,
            rows,
        };
    }
}

/// The scene's `IMAGES` and cube maps, decoded to plain pixels: plain data,
/// so it crosses from the decoder thread to the render thread, which only
/// uploads it (G-10).
struct Pictures {
    images: Vec<Result<DecodedImage, String>>,
    cubemaps: Vec<Result<assets::CubeFaces, String>>,
}

/// A decoded picture and, for a mipmapped one, its smaller levels, made on
/// the decoding thread so the render thread only sends them (G-10).
struct DecodedImage {
    base: image::RgbaImage,
    /// Levels 1 and up, each half the one before (down to 1x1).
    mips: Vec<image::RgbaImage>,
}

/// The picture at half its size (at least 1x1) by averaging each 2x2 block,
/// reading the edge texel again where a side is odd, as the GPU's
/// `glGenerateMipmap` does for the sizes a picture usually has.
fn halve(src: &image::RgbaImage) -> image::RgbaImage {
    let (sw, sh) = src.dimensions();
    let (dw, dh) = ((sw / 2).max(1), (sh / 2).max(1));
    let raw = src.as_raw();
    let mut out = image::RgbaImage::new(dw, dh);
    let texel = |x: u32, y: u32, c: usize| -> u32 {
        let index = (y.min(sh - 1) as usize * sw as usize + x.min(sw - 1) as usize) * 4 + c;
        raw.get(index).copied().map_or(0, u32::from)
    };
    for (x, y, pixel) in out.enumerate_pixels_mut() {
        for c in 0..4 {
            let sum = texel(2 * x, 2 * y, c)
                + texel(2 * x + 1, 2 * y, c)
                + texel(2 * x, 2 * y + 1, c)
                + texel(2 * x + 1, 2 * y + 1, c);
            pixel.0[c] = ((sum + 2) / 4) as u8;
        }
    }
    out
}

/// The levels 1 and up of `base`, each half the one before, down to 1x1.
fn mip_chain(base: &image::RgbaImage) -> Vec<image::RgbaImage> {
    let mut mips: Vec<image::RgbaImage> = Vec::new();
    loop {
        let last = mips.last().unwrap_or(base);
        if last.width() <= 1 && last.height() <= 1 {
            break;
        }
        let next = halve(last);
        mips.push(next);
    }
    mips
}

/// A picture with its whole mip chain when `mipmapped`.
fn with_mips(base: image::RgbaImage, mipmapped: bool) -> DecodedImage {
    let mips = if mipmapped {
        mip_chain(&base)
    } else {
        Vec::new()
    };
    DecodedImage { base, mips }
}

/// The pictures between decode and a finished player (G-10).
#[derive(Default)]
struct Staged {
    images: Vec<StagedImage>,
    cubemaps: Vec<Result<assets::CubeFaces, String>>,
}

/// One `IMAGES` entry on its way up to the GPU.
enum StagedImage {
    /// Pixels, the texture made for them, and the rows already sent.
    Uploading {
        pixels: DecodedImage,
        texture: Option<Texture>,
        /// The mip level being sent (0 is the picture itself).
        level: u32,
        /// Rows of that level already sent.
        rows_done: u32,
    },
    Done(Texture),
    /// Why the picture is black.
    Failed(String),
}

/// Reads and decodes every picture `def` names, flipped as each asks. No GL.
fn decode_pictures(dir: &Path, def: &SceneDef) -> Pictures {
    Pictures {
        images: def
            .images
            .iter()
            .map(|image| {
                decode_image(&dir.join(&image.path), image)
                    .map(|base| with_mips(base, image.filter == Filter::Mipmap))
            })
            .collect(),
        cubemaps: def
            .cubemaps
            .iter()
            .map(|cube| assets::load_cubemap(dir, cube))
            .collect(),
    }
}

/// What the picture-decoding thread does first (G-10): how long to wait and
/// a function to run on it, both set by a host before it begins a scene.
/// Process-wide, because the thread is started inside `begin`.
static DECODE_DELAY_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static DECODE_HOOK: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Makes each scene's picture decoder wait `delay` before it starts, so a
/// bench can see whether a stall moves with the decode (G-10). Zero by default.
pub fn set_picture_decode_delay(delay: std::time::Duration) {
    DECODE_DELAY_MS.store(
        u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// Runs `hook` first thing on each picture-decoding thread, once per thread
/// (the host passes `strobe_diag::threads::lower_current_priority`, which this
/// crate may not call itself). The first call sets it; later ones are ignored.
pub fn set_picture_decode_hook(hook: fn()) {
    // A second call finds it set; the first hook stands.
    let _ = DECODE_HOOK.set(hook);
}

/// Starts [`decode_pictures`] on its own thread when the scene has any
/// pictures and the platform gives a thread.
fn spawn_pictures(scene: &SceneFolder) -> Option<std::thread::JoinHandle<Pictures>> {
    if scene.def.images.is_empty() && scene.def.cubemaps.is_empty() {
        return None;
    }
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = scene.dir.clone();
        let def = scene.def.clone();
        std::thread::Builder::new()
            .name("scene-pictures".to_string())
            .spawn(move || {
                if let Some(hook) = DECODE_HOOK.get() {
                    hook();
                }
                let delay = DECODE_DELAY_MS.load(std::sync::atomic::Ordering::Relaxed);
                if delay > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(delay));
                }
                decode_pictures(&dir, &def)
            })
            .ok()
    }
}

impl std::fmt::Debug for PendingPlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingPlayer")
            .field("scene", &self.def.title)
            .field("programs", &self.started.len())
            .finish_non_exhaustive()
    }
}

/// Who waits for a scene's first draw behind a live picture (D1178, D1210).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settle {
    /// Somebody asked for the scene: a second or two.
    Asked,
    /// Nobody yet, and others can be built meanwhile: as long as the library
    /// waits, five seconds or as long again as the build took.
    Ahead,
}

/// How long a scene is left to settle after a build of `took`. For one that
/// was asked for a fifth of it, between one second and two. On ANGLE-D3D11 the driver held a
/// first draw for 3 to 15% of the link's time (T480: 289 ms after 9.1 s, 866 ms
/// after 6.1 s; RX 580: 240 ms after 3.2 s). The show plays on meanwhile, so a
/// fifth longer to wait is better than a picture that stops. Not less than a
/// second: with other scenes at the driver a short build says little of what it
/// still has to do (T480: 134 ms after 67 ms of waiting for a build of 335 ms).
fn settle_time(settle: Settle, took: std::time::Duration) -> std::time::Duration {
    let secs = std::time::Duration::from_secs;
    match settle {
        _ if took.is_zero() => took,
        Settle::Asked => (took / 5).clamp(secs(1), secs(2)),
        Settle::Ahead => took.max(secs(5)),
    }
}

/// When a build began, and when the last of its programs was taken from the
/// driver ([`finish_program`]). What a driver does after the link is waited
/// for from there and not from the link: nothing says it starts earlier
/// (D1178).
#[derive(Debug, Clone, Copy)]
struct Clock {
    begun: std::time::Instant,
    taken: Option<std::time::Instant>,
}

impl Clock {
    /// A program was taken at `now`, with `left` still with the driver.
    fn took(&mut self, now: std::time::Instant, left: usize) {
        if left == 0 && self.taken.is_none() {
            self.taken = Some(now);
        }
    }

    /// How long the build took, once its last program was taken.
    fn build(&self) -> Option<std::time::Duration> {
        self.taken
            .map(|taken| taken.saturating_duration_since(self.begun))
    }

    /// Whether [`settle_time`] has passed at `now` since the last program was
    /// taken.
    fn settled(&self, now: std::time::Instant, settle: Settle) -> bool {
        match (self.taken, self.build()) {
            (Some(taken), Some(build)) => {
                now.saturating_duration_since(taken) >= settle_time(settle, build)
            }
            (None, _) | (_, None) => false,
        }
    }
}

impl PendingPlayer {
    /// Whether every program is compiled and linked, so [`Self::finish`]
    /// will not wait on the driver. A poll, cheap enough for once a frame.
    /// Always true on a driver without background compiles.
    pub fn ready(&self, gl: &Gl) -> bool {
        self.pictures
            .as_ref()
            .is_none_or(std::thread::JoinHandle::is_finished)
            && self.started.iter().all(|started| started.finished(gl))
    }

    /// [`Self::ready`], for a scene somebody asked for that is drawn as soon
    /// as it is built.
    ///
    /// Behind a live picture, on a driver that goes on after the link
    /// ([`crate::gl::FirstDraw::Settles`]), a scene with a program new to it
    /// has its programs taken first, one a call, and is given
    /// [`settle_time`] from the last one: its first draw would hold the show
    /// for what the driver still has to do (D1178). A program that turns out
    /// not to link is told by the next [`Self::advance`] or [`Self::finish`].
    pub fn ready_to_draw(&mut self, gl: &Gl, caps: &Caps, settle: Settle) -> bool {
        if !self.ready(gl) {
            return false;
        }
        if !self.made_new || !gl.settles() || self.failed.is_some() {
            return true;
        }
        if !self.started.is_empty() {
            if let Err(error) = self.take_program(gl, caps) {
                self.failed = Some(error);
                return true;
            }
            return false;
        }
        match (self.clock, crate::gl::prime::now()) {
            (Some(clock), Some(now)) => clock.settled(now, settle),
            (None, _) | (_, None) => true,
        }
    }

    /// Takes the finished programs from the driver, as many as fit `budget`
    /// (at least one), for a host that waits before the first draw by itself:
    /// how long the build took once the last is taken, `None` before. Only
    /// once [`Self::ready`].
    pub fn take_programs(
        &mut self,
        gl: &Gl,
        caps: &Caps,
        budget: std::time::Duration,
    ) -> Result<Option<std::time::Duration>, PlayerError> {
        let watch = Watch::start();
        while !self.started.is_empty() {
            self.take_program(gl, caps)?;
            if watch.ms() >= budget.as_secs_f64() * 1000.0 {
                break;
            }
        }
        Ok(self.build_time())
    }

    /// How long the build took until its last program was taken from the
    /// driver; `None` while one is not. Zero where there is no clock.
    pub fn build_time(&self) -> Option<std::time::Duration> {
        if !self.started.is_empty() {
            return None;
        }
        Some(
            self.clock
                .and_then(|clock| clock.build())
                .unwrap_or_default(),
        )
    }

    /// Takes the next program from the driver: how its link went, its
    /// locations, its samplers' units.
    fn take_program(&mut self, gl: &Gl, caps: &Caps) -> Result<(), PlayerError> {
        if self.started.is_empty() {
            return Ok(());
        }
        let program = self.started.remove(0);
        let compiled = finish_program(
            gl,
            caps,
            &self.def,
            &self.extras,
            self.vertex.as_ref(),
            program,
        )?;
        self.assembly.finished.push(Rc::new(compiled));
        if let (Some(clock), Some(now)) = (self.clock.as_mut(), crate::gl::prime::now()) {
            clock.took(now, self.started.len());
            if let Some(build) = clock.build() {
                log::debug!(
                    "{}: its last program was taken {:.0} ms after the build began",
                    self.def.title,
                    build.as_secs_f64() * 1000.0
                );
            }
        }
        Ok(())
    }

    /// Whether the driver has finished none of the programs it still has for
    /// [`crate::silence::COMPLETION_LIMIT`]: its completion may never come, and waiting for it
    /// would hold up whatever is queued behind this scene for the rest of the
    /// run (D1164). Ask at each poll that finds the build not
    /// [`Self::ready`]: only the time between polls is counted. A program with
    /// the link helper is under the helper's own limit and never overdue here.
    pub fn overdue(&mut self, gl: &Gl) -> bool {
        let unfinished = self
            .started
            .iter()
            .filter(|started| match started.build {
                Build::Compiled(_) => true,
                Build::Driver { .. } => !started.finished(gl),
                Build::Waiting(_) | Build::Cached(_) | Build::Helper { .. } => false,
            })
            .count();
        let limit = gl
            .withheld_limit()
            .unwrap_or(crate::silence::COMPLETION_LIMIT);
        let waited = self.silence.poll(unfinished);
        unfinished > 0 && waited >= limit
    }

    /// Sends the scene's decoded pictures to the GPU, at most about
    /// `budget` bytes of pixels in this call, in bands of whole rows (G-10):
    /// a host calls it once a frame after [`Self::ready`] and finishes when
    /// it returns `true`, so a 4096-square picture does not stall a frame.
    /// The mipmaps of a picture that wants them are made when its last band
    /// is in. [`Self::finish`] uploads anything left, so a host that never
    /// calls this behaves as before. Cube maps go up whole in `finish`.
    pub fn stage_pictures(&mut self, gl: &Gl, budget: usize) -> bool {
        // The player has them already. Asked again, this would decode every
        // picture a second time, on this thread (D1177).
        if self.assembly.player.is_some() {
            return true;
        }
        self.stage(gl, budget, false)
    }

    /// Records each staging step's time from now on, for
    /// [`Self::take_staging_trace`].
    pub fn trace_staging(&mut self) {
        self.trace.get_or_insert_with(Vec::new);
    }

    /// The staging steps since the last call, oldest first; empty unless
    /// [`Self::trace_staging`] was called.
    pub fn take_staging_trace(&mut self) -> Vec<StageEvent> {
        self.trace.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Whether pictures are still to go up: the decoder is not done, or a
    /// picture has rows left. A [`Self::finish`] while this is true uploads
    /// the rest in that one call.
    pub fn pictures_pending(&self) -> bool {
        match &self.staged {
            None => self.pictures.is_some() || !self.def.images.is_empty(),
            Some(staged) => staged
                .images
                .iter()
                .any(|slot| matches!(slot, StagedImage::Uploading { .. })),
        }
    }

    /// [`Self::stage_pictures`] with `force`: wait for the decoder rather
    /// than return `false` while it works. Only `finish` forces, because a
    /// host that polls [`Self::ready`] first (as the app does) never has to,
    /// and a host that does not must not stall in a staging call.
    fn stage(&mut self, gl: &Gl, budget: usize, force: bool) -> bool {
        if self.staged.is_none() {
            let started = self.trace.is_some().then(crate::gl::prime::now).flatten();
            if !force
                && self
                    .pictures
                    .as_ref()
                    .is_some_and(|handle| !handle.is_finished())
            {
                return false;
            }
            let decoded = match self.pictures.take() {
                Some(handle) => handle.join().unwrap_or_else(|_| Pictures {
                    images: self
                        .def
                        .images
                        .iter()
                        .map(|_| Err("the picture decoder stopped".to_string()))
                        .collect(),
                    cubemaps: self
                        .def
                        .cubemaps
                        .iter()
                        .map(|_| Err("the picture decoder stopped".to_string()))
                        .collect(),
                }),
                None => decode_pictures(&self.scene.dir, &self.def),
            };
            self.staged = Some(Staged {
                images: decoded
                    .images
                    .into_iter()
                    .map(|decoded| match decoded {
                        Ok(pixels) => StagedImage::Uploading {
                            pixels,
                            texture: None,
                            level: 0,
                            rows_done: 0,
                        },
                        Err(message) => StagedImage::Failed(message),
                    })
                    .collect(),
                cubemaps: decoded.cubemaps,
            });
            if let Some(trace) = self.trace.as_mut() {
                trace.push(StageEvent {
                    what: "join",
                    level: 0,
                    rows: 0,
                    bytes: 0,
                    micros: micros_since(started),
                });
            }
        }
        let Some(staged) = self.staged.as_mut() else {
            return true;
        };
        let trace = &mut self.trace;
        let mut left = budget;
        for (slot, def) in staged.images.iter_mut().zip(&self.def.images) {
            let StagedImage::Uploading {
                pixels,
                texture,
                level,
                rows_done,
            } = slot
            else {
                continue;
            };
            if left == 0 {
                return false;
            }
            let (width, height) = pixels.base.dimensions();
            let sampling = sampling_for(def.wrap, def.filter);
            let target = match texture {
                Some(texture) => texture,
                None => {
                    // The whole chain's storage is made here, with no pixels:
                    // a driver defers the memory to the first band.
                    let made_at = trace.is_some().then(crate::gl::prime::now).flatten();
                    let made = if pixels.mips.is_empty() {
                        gl.texture_2d(width as i32, height as i32, Format::Rgba8, sampling, None)
                    } else {
                        gl.texture_2d_mipped(width as i32, height as i32, Format::Rgba8, sampling)
                    };
                    if let Some(trace) = trace.as_mut() {
                        trace.push(StageEvent {
                            what: "alloc",
                            level: 0,
                            rows: 0,
                            bytes: 0,
                            micros: micros_since(made_at),
                        });
                    }
                    match made {
                        Ok(made) => texture.insert(made),
                        Err(message) => {
                            *slot = StagedImage::Failed(message);
                            continue;
                        }
                    }
                }
            };
            let mut failed = false;
            // Each level goes up in bands of rows under the budget, one
            // after the other: no call (and no `glGenerateMipmap`) is more
            // than a band's work.
            loop {
                let band = next_band(level, rows_done, left, |n| match n {
                    0 => Some(pixels.base.dimensions()),
                    n => pixels.mips.get(n as usize - 1).map(|m| m.dimensions()),
                });
                let Band::Send {
                    level: at,
                    first,
                    rows,
                } = band
                else {
                    break;
                };
                let current = match at {
                    0 => Some(&pixels.base),
                    n => pixels.mips.get(n as usize - 1),
                };
                let row_bytes = current.map_or(1, |c| (c.width() as usize * 4).max(1));
                let from = first as usize * row_bytes;
                let to = from + rows as usize * row_bytes;
                let sent_at = trace.is_some().then(crate::gl::prime::now).flatten();
                let sent = current
                    .and_then(|c| c.as_raw().get(from..to))
                    .ok_or_else(|| "a picture's rows ran past its pixels".to_string())
                    .and_then(|band| {
                        gl.upload_level_rows(target, at, first as i32, rows as i32, band)
                    });
                if let Err(message) = sent {
                    log::warn!("a scene picture would not upload: {message}");
                    failed = true;
                    break;
                }
                if let Some(trace) = trace.as_mut() {
                    trace.push(StageEvent {
                        what: "band",
                        level: at,
                        rows,
                        bytes: to - from,
                        micros: micros_since(sent_at),
                    });
                }
                *rows_done += rows;
                left = left.saturating_sub(to - from);
            }
            let finished = *level as usize > pixels.mips.len();
            if failed {
                *slot = StagedImage::Failed("the picture would not upload".to_string());
            } else if finished && let Some(done) = texture.take() {
                *slot = StagedImage::Done(done);
            }
        }
        !staged
            .images
            .iter()
            .any(|slot| matches!(slot, StagedImage::Uploading { .. }))
    }

    /// The scene's title.
    pub fn title(&self) -> &str {
        &self.def.title
    }

    /// The script uniforms this build declares, as [`ScenePlayer::extras`]
    /// will report them, so a second player can declare the same (D860).
    pub fn extras(&self) -> &[(String, ExtraType)] {
        &self.extras
    }

    /// Finishes the build: reads how each program went (waiting for the
    /// driver if it is not done), resolves locations, and allocates
    /// textures and targets, as [`ScenePlayer::with_extras`] does.
    pub fn finish(self, gl: &Gl, caps: &Caps) -> Result<ScenePlayer, PlayerError> {
        ScenePlayer::assemble(self, gl, caps)
    }

    /// Does the work [`Self::finish`] would, a step at a time: each program
    /// finished (its binary loaded, its locations looked up), then the
    /// textures, media and final targets, then each pass's targets
    /// allocated and cleared, one pass per step. Steps run until `budget` is
    /// spent (at least one runs), and `true` says the build is complete so
    /// [`Self::finish`] only hands it over. `None` runs every step. A host
    /// behind a playing scene gives a budget so no frame waits for the
    /// whole build (D1117). Dropped half-way, the pending player frees what
    /// it made. A step's error is the build's.
    pub fn advance(
        &mut self,
        gl: &Gl,
        caps: &Caps,
        budget: Option<std::time::Duration>,
    ) -> Result<bool, PlayerError> {
        let watch = Watch::start();
        loop {
            if self.step(gl, caps)? {
                return Ok(true);
            }
            if let Some(budget) = budget
                && watch.ms() >= budget.as_secs_f64() * 1000.0
            {
                return Ok(false);
            }
        }
    }

    /// One unit of [`Self::advance`]; `true` when none is left.
    fn step(&mut self, gl: &Gl, caps: &Caps) -> Result<bool, PlayerError> {
        let mut lap = self.assembly.lap.take().unwrap_or_else(Lap::start);
        lap.resume();
        let done = self.step_with(gl, caps, &mut lap);
        let finished = matches!(done, Ok(true));
        if finished {
            if let Some(player) = self.assembly.player.as_ref() {
                lap.report(&player.def.title);
            }
        } else {
            self.assembly.lap = Some(lap);
        }
        done
    }

    fn step_with(&mut self, gl: &Gl, caps: &Caps, lap: &mut Lap) -> Result<bool, PlayerError> {
        if let Some(error) = self.failed.take() {
            return Err(error);
        }
        // A host that did not call `resolve` gets every program handed over
        // together, so a helper still links them side by side.
        if self.has_waiting() {
            self.resolve(gl, None)?;
            lap.mark("hand-over");
            return Ok(false);
        }
        if !self.started.is_empty() {
            self.take_program(gl, caps)?;
            lap.mark("programs");
            return Ok(false);
        }
        if self.assembly.player.is_none() {
            let (player, programs) = ScenePlayer::build_core(self, gl, caps, lap)?;
            self.assembly.player = Some(Box::new(player));
            self.assembly.programs = programs;
            return Ok(false);
        }
        let Some(player) = self.assembly.player.as_mut() else {
            return Ok(true);
        };
        if player.owes_target() {
            player.allocate_owed()?;
            lap.mark("pass targets");
            return Ok(false);
        }
        let index = player.passes.len();
        if index < player.def.passes.len() {
            let Some(program) = self.assembly.programs.get(index).cloned() else {
                return Err(PlayerError::Program {
                    pass: index,
                    message: "link: a pass has no program".to_string(),
                });
            };
            let state = player.allocate_pass(
                index,
                program,
                player.render_size,
                &[],
                &[],
                Making::Step {
                    probe: self.probe_sizes,
                },
            )?;
            player.passes.push(state);
            lap.mark("pass targets");
            if player.passes.len() == player.def.passes.len() && !player.owes_target() {
                player.note_float_passes(caps);
                return Ok(true);
            }
            return Ok(false);
        }
        Ok(true)
    }

    fn has_waiting(&self) -> bool {
        self.started
            .iter()
            .any(|started| matches!(started.build, Build::Waiting(_) | Build::Compiled(_)))
    }

    /// Looks the programs of a [`Handover::deferred`] build up in the cache
    /// and hands the rest to the helper, as many as fit `budget` (at least
    /// one); `true` once none is waiting. A host polls this before
    /// [`Self::ready`] (G-15, D1123).
    pub fn resolve(
        &mut self,
        gl: &Gl,
        budget: Option<std::time::Duration>,
    ) -> Result<bool, PlayerError> {
        let watch = Watch::start();
        while let Some(at) = self
            .started
            .iter()
            .position(|started| matches!(started.build, Build::Waiting(_)))
        {
            let waiting = self.started.remove(at);
            let Started {
                source,
                user_code,
                file,
                pass,
                target,
                build,
                ..
            } = waiting;
            let preread = match build {
                Build::Waiting(preread) => preread,
                Build::Cached(_)
                | Build::Compiled(_)
                | Build::Driver { .. }
                | Build::Helper { .. } => None,
            };
            let handed = start_program(
                gl,
                self.vertex.as_ref(),
                &self.vertex_source,
                source,
                user_code,
                file,
                pass,
                target,
                preread,
                budget.is_some(),
            )?;
            self.made_new |= handed.is_made_new();
            // One binary a call on ANGLE: the T480's driver crashed once,
            // on a thread of its own, while a second was loaded right behind
            // a first. That the two are connected is a guess (D1178).
            let spaced = matches!(handed.build, Build::Cached(_))
                && gl.first_draw() == crate::gl::FirstDraw::Settles;
            self.started.insert(at, handed);
            if spaced && budget.is_some() {
                break;
            }
            if let Some(budget) = budget
                && watch.ms() >= budget.as_secs_f64() * 1000.0
            {
                break;
            }
        }
        // The links, for the programs whose compile the driver has done.
        // With no budget a program an earlier budgeted call left compiling is
        // linked at once, finished or not: the caller waits for the result.
        let Some(vertex) = self.vertex.as_ref() else {
            return Ok(!self.has_waiting());
        };
        let mut linked = false;
        for started in &mut self.started {
            // At least one a call, as for the compiles.
            if linked
                && let Some(budget) = budget
                && watch.ms() >= budget.as_secs_f64() * 1000.0
            {
                break;
            }
            let Build::Compiled(fragment) = &started.build else {
                continue;
            };
            if budget.is_some() && (gl.withholds(&started.source) || !gl.shader_finished(fragment))
            {
                continue;
            }
            let pass = started.pass;
            let Build::Compiled(fragment) =
                std::mem::replace(&mut started.build, Build::Waiting(None))
            else {
                continue;
            };
            let program = gl
                .start_link(vertex, &fragment)
                .map_err(|log| PlayerError::Program {
                    pass,
                    message: format!("link: {log}"),
                })?;
            started.build = Build::Driver { program, fragment };
            linked = true;
        }
        Ok(!self.has_waiting())
    }

    /// Whether one of its programs was not in the cache and is made by this
    /// build, so the driver may still have it to finish at its first draw
    /// (D1178). Known once [`Self::resolve`] has said `true`.
    pub fn made_new(&self) -> bool {
        self.made_new
    }

    /// Makes every pass target one texel, in its real format, filter and
    /// buffering, for a scene prepared behind a show and parked (D1119): the
    /// driver specialises a program by those, a big allocation behind a
    /// playing scene waits for the show's GPU work (55 to 97 ms on the T480),
    /// and the targets are rebuilt at their real size (a literal or
    /// `FIXED_SIZE` pass at that size) by [`ScenePlayer::reallocate`] before
    /// the scene is shown. Call before the first [`Self::advance`].
    pub fn probe_sizes(&mut self) {
        self.probe_sizes = true;
    }

    /// The built player, after [`Self::advance`] returned `true`.
    fn take_built(&mut self) -> Result<ScenePlayer, PlayerError> {
        self.assembly
            .player
            .take()
            .map(|player| *player)
            .ok_or_else(|| PlayerError::Resource("the player was not fully built".to_string()))
    }
}

/// One pass program handed to the driver, and what its errors are told in
/// terms of.
struct Started {
    build: Build,
    /// Where to keep the binary once the program links from source; `None`
    /// when the cache is off or this program came from it.
    store_key: Option<String>,
    /// The assembled shader.
    source: String,
    /// The pass's code as the scene holds it.
    user_code: String,
    /// The file it came from.
    file: String,
    pass: usize,
    /// The format of the target it draws into.
    target: Format,
}

impl Started {
    /// Whether it is being made, not found in the cache.
    fn is_made_new(&self) -> bool {
        !matches!(self.build, Build::Cached(_) | Build::Waiting(_))
    }

    /// Whether finishing it will not wait.
    fn finished(&self, gl: &Gl) -> bool {
        let withheld = matches!(self.build, Build::Driver { .. }) && gl.withholds(&self.source);
        !withheld && self.build.finished(gl)
    }
}

/// What a host prepared ahead of [`ScenePlayer::begin_with`], off the thread
/// that draws (G-15, D1123).
#[derive(Debug, Default)]
pub struct Handover {
    /// Every pass's fragment text ([`ScenePlayer::prepare_fragments`]); used
    /// when the script adds no uniforms.
    pub fragments: Option<Vec<String>>,
    /// What the program cache held for each of those texts, looked up with
    /// them ([`ScenePlayer::prepare_binaries`]); used with them.
    pub binaries: Option<Vec<crate::progcache::Preread>>,
    /// Leave each program's cache lookup and hand-over to
    /// [`PendingPlayer::resolve`], a few a frame.
    pub deferred: bool,
}

/// Where one pass program is being made.
enum Build {
    /// Not yet looked up in the cache nor handed to anybody
    /// ([`Handover::deferred`]); [`PendingPlayer::resolve`] does it.
    Waiting(Option<crate::progcache::Preread>),
    /// From the program cache: already linked (G-14).
    Cached(crate::gl::Program),
    /// The fragment stage is with the driver and the link is not started:
    /// [`PendingPlayer::resolve`] starts it once the compile is done (D1132).
    Compiled(crate::gl::Shader),
    /// Handed to the driver on this context, with the fragment stage kept
    /// to read its log (D555).
    Driver {
        program: crate::gl::Program,
        fragment: crate::gl::Shader,
    },
    /// Handed to the link helper (G-15), with what it takes to load the
    /// binary it stores, or to build the program here if it fails.
    Helper {
        ticket: Ticket,
        key: String,
        vertex_source: Rc<str>,
        /// Asked for as the library's preparation, not by the performer: a
        /// program the helper does not deliver is skipped, never built on
        /// the frame thread behind a playing scene.
        background: bool,
    },
}

impl Build {
    /// Whether finishing it will not wait.
    fn finished(&self, gl: &Gl) -> bool {
        match self {
            Self::Waiting(_) | Self::Compiled(_) => false,
            Self::Cached(_) => true,
            Self::Driver { program, .. } => gl.link_finished(program),
            Self::Helper { ticket, .. } => ticket.is_ready(),
        }
    }
}

/// The format pass `index` draws into: the final pass's frame is 8-bit, the
/// others' what the pass and the driver allow.
fn target_format(def: &SceneDef, index: usize, caps: &Caps, float: FloatPrecision) -> Format {
    match def.passes.get(index).filter(|_| index != def.final_pass()) {
        Some(pass) => {
            let precision = if pass.full_precision {
                FloatPrecision::Full
            } else {
                float
            };
            caps.pass_format(pass.float, precision, pass.filter == Filter::Nearest)
        }
        None => Format::Rgba8,
    }
}

/// Hands one pass program to the driver: its fragment shader is compiled
/// and linked with `vertex`, and nothing waits for either (D555).
#[expect(
    clippy::too_many_arguments,
    reason = "one pass program's sources, names and what the cache already held"
)]
fn start_program(
    gl: &Gl,
    vertex: Option<&crate::gl::Shader>,
    vertex_source: &str,
    source: String,
    user_code: String,
    file: String,
    pass: usize,
    target: Format,
    preread: Option<crate::progcache::Preread>,
    defer_link: bool,
) -> Result<Started, PlayerError> {
    let refused = |log: String| PlayerError::Program {
        pass,
        message: format!("link: {log}"),
    };
    // A stored binary skips the compile; any trouble with it is a miss
    // and the program is built from source as before (G-14).
    let store_key = match gl.cached_program_with(vertex_source, &source, preread) {
        CacheLookup::Hit(program) => {
            return Ok(Started {
                build: Build::Cached(program),
                store_key: None,
                source,
                user_code,
                file,
                pass,
                target,
            });
        }
        CacheLookup::Miss(key) => Some(key),
        CacheLookup::Off => None,
    };
    let build = match vertex {
        Some(vertex) => {
            let fragment = gl
                .start_compile(Stage::Fragment, &source)
                .map_err(refused)?;
            if defer_link && gl.compiles_in_parallel() {
                // The link of a program whose compile is still running waits
                // for it in the driver's call (60 to 97 ms for a big scene on
                // the RX 580, with the compile itself returning in 1 ms);
                // linked after the compile is done it takes a few
                // (D1132). `PendingPlayer::resolve` links it then.
                Build::Compiled(fragment)
            } else {
                let program = gl.start_link(vertex, &fragment).map_err(refused)?;
                Build::Driver { program, fragment }
            }
        }
        // A helper that is gone answers with a ticket that is lost at once,
        // and the program is built on this thread in `finish`. Without a
        // cache key there is nowhere for the helper to put the binary.
        None => match &store_key {
            Some(key) => Build::Helper {
                ticket: gl.submit_link(key, vertex_source, &source, target),
                key: key.clone(),
                vertex_source: Rc::from(vertex_source),
                background: gl.linking_in_background(),
            },
            None => {
                return Err(refused(
                    "the vertex stage was not built and there is no cache key".to_string(),
                ));
            }
        },
    };
    Ok(Started {
        build,
        store_key,
        source,
        user_code,
        file,
        pass,
        target,
    })
}

/// Reads how one started program went and resolves its locations.
fn finish_program(
    gl: &Gl,
    caps: &Caps,
    def: &SceneDef,
    extras: &[(String, ExtraType)],
    vertex: Option<&crate::gl::Shader>,
    started: Started,
) -> Result<Compiled, PlayerError> {
    let Started {
        build,
        store_key,
        source,
        user_code,
        file,
        pass,
        target: _,
    } = started;
    let failed = |failure: LinkFailure| match failure {
        LinkFailure::Fragment(log) => PlayerError::Program {
            pass,
            message: describe_log(
                &log,
                Fragment {
                    source: &source,
                    user_code: &user_code,
                    file: &file,
                },
            ),
        },
        LinkFailure::Vertex(log) => PlayerError::Program {
            pass,
            message: format!("vertex: {log}"),
        },
        LinkFailure::Link(log) => PlayerError::Program {
            pass,
            message: format!("link: {log}"),
        },
    };
    let began = Watch::start();
    let how = match &build {
        Build::Waiting(_) | Build::Compiled(_) => "never handed over",
        Build::Cached(_) => "from the cache",
        Build::Driver { .. } => "linked here",
        Build::Helper { .. } => "from the helper",
    };
    let program = match build {
        Build::Waiting(_) | Build::Compiled(_) => {
            return Err(PlayerError::Resource(format!(
                "pass {pass}'s program was never handed over"
            )));
        }
        // From the program cache: already linked.
        Build::Cached(program) => program,
        Build::Driver { program, fragment } => {
            let Some(vertex) = vertex else {
                return Err(PlayerError::Program {
                    pass,
                    message: "link: the vertex stage was not built".to_string(),
                });
            };
            let program = gl.finish_link(program, vertex, &fragment).map_err(failed)?;
            drop(fragment);
            if let Some(key) = &store_key {
                gl.store_program(key, &program);
            }
            program
        }
        Build::Helper {
            ticket,
            key,
            vertex_source,
            background,
        } => {
            // The helper stored its binary under `key`: loaded here as any
            // cache hit. Anything else (no answer, a refused binary) is the
            // helper's trouble, never the scene's: build it here, and only a
            // failure here is the scene's own.
            let (answer, supplied) = ticket.wait_with_binary();
            let from_helper = match answer {
                Answer::Stored => match gl.cached_program_with(
                    &vertex_source,
                    &source,
                    supplied.map(crate::progcache::Preread::Found),
                ) {
                    CacheLookup::Hit(program) => Some(program),
                    CacheLookup::Miss(_) | CacheLookup::Off => None,
                },
                Answer::Failed => None,
                Answer::Deferred => None,
                Answer::Refused => {
                    return Err(PlayerError::Program {
                        pass,
                        message: crate::helper::REFUSED.to_string(),
                    });
                }
                // Too slow to prepare behind a show is not a scene's fault.
                Answer::TimedOut if background => {
                    return Err(PlayerError::Deferred(crate::helper::TIMED_OUT.to_string()));
                }
                Answer::TimedOut => {
                    return Err(PlayerError::Program {
                        pass,
                        message: crate::helper::TIMED_OUT.to_string(),
                    });
                }
            };
            match from_helper {
                Some(program) => program,
                None if background => {
                    return Err(PlayerError::Deferred(format!(
                        "the link helper gave no program for pass {pass} ({key}); not built on the frame thread while a scene may be playing"
                    )));
                }
                None => {
                    log::warn!(
                        "link helper gave no program for pass {pass} ({key}); building it on the frame thread"
                    );
                    let vertex = gl
                        .compile(Stage::Vertex, &vertex_source)
                        .map_err(|log| failed(LinkFailure::Vertex(log)))?;
                    let fragment = gl
                        .compile(Stage::Fragment, &source)
                        .map_err(|log| failed(LinkFailure::Fragment(log)))?;
                    let program = gl
                        .link(&vertex, &fragment)
                        .map_err(|log| failed(LinkFailure::Link(log)))?;
                    gl.store_program(&key, &program);
                    program
                }
            }
        }
    };
    let obtained = began.ms();
    log::debug!(
        "{}: pass {pass}: program {how} in {obtained:.1} ms",
        def.title
    );
    let lookups = std::cell::Cell::new(0_u32);
    let loc = |name: &str| {
        lookups.set(lookups.get() + 1);
        gl.uniform_location(&program, name)
    };

    gl.use_program(&program);
    // Only the samplers the linked program uses take a unit, numbered from
    // 0 in this program, so a scene that declares many images or passes and
    // reads a few never runs past the driver's units (D411). Each program
    // keeps its own list, so its numbering is nobody else's business; every
    // active sampler still has a unit of its own, so a samplerCube never
    // shares one with a sampler2D, which GL rejects at draw time.
    let limit = u32::try_from(caps.info.max_texture_units).unwrap_or(0);
    let mut samplers = Vec::new();
    let mut alias_units = Vec::new();
    let mut unit = 0_u32;
    let mut wanted = 0_u32;
    let mut assign = |name: &str, source: Source| -> Option<u32> {
        let location = gl.uniform_location(&program, name)?;
        wanted += 1;
        if limit == 0 || unit < limit {
            gl.uniform_i32(&location, unit as i32);
            samplers.push((source, unit));
            unit += 1;
            return Some(unit - 1);
        }
        None
    };
    let mut assign = |name: &str, source: Source| -> Option<u32> {
        lookups.set(lookups.get() + 1);
        assign(name, source)
    };
    assign("syn_FinalPass", Source::FinalPass);
    assign("syn_Media", Source::Media);
    assign("syn_Spectrum", Source::Spectrum);
    assign("syn_LevelTrail", Source::LevelTrail);
    assign("strobe_ShadertoyAudio", Source::ShadertoyAudio);
    for (j, p) in def.passes.iter().enumerate() {
        if let Some(target) = &p.target {
            assign(target, Source::Pass(j));
            // Other names for the same target, read with settings of their
            // own through a sampler object (I-15).
            for (k, alias) in p.aliases.iter().enumerate() {
                if let Some(unit) = assign(&alias.name, Source::Pass(j)) {
                    alias_units.push((unit, j, k));
                }
            }
        }
    }
    for (i, image) in def.images.iter().enumerate() {
        assign(&image.name, Source::Image(i));
    }
    for (i, cube) in def.cubemaps.iter().enumerate() {
        assign(&cube.name, Source::Cubemap(i));
    }
    // A driver normally refuses this at link time; one that does not would
    // leave the samplers past the last unit reading whatever unit 0 holds.
    if limit > 0 && wanted > limit {
        return Err(PlayerError::Program {
            pass,
            message: format!(
                "link: the pass samples {wanted} textures, and this GPU allows {limit} in one \
                 pass (GL_MAX_TEXTURE_IMAGE_UNITS)"
            ),
        });
    }

    let sampler_lookups_done = began.ms();
    let compiled = Compiled {
        rendersize: loc("RENDERSIZE"),
        time: loc("TIME"),
        framecount: loc("FRAMECOUNT"),
        date: loc("strobe_Date"),
        vr: [
            loc("strobe_VrEye"),
            loc("strobe_VrBasis"),
            loc("strobe_VrTan"),
        ],
        fit_or_fill: loc("_Fit_or_Fill"),
        import_clock: loc("strobe_ImportClock"),
        sample_rate: loc("strobe_SampleRate"),
        passindex: loc("PASSINDEX"),
        mouse: [loc("_mouse"), loc("_click"), loc("_muv"), loc("_muvc")],
        media_type: loc("syn_MediaType"),
        audio: SCALARS.iter().map(|name| loc(name)).collect(),
        controls: def.controls.iter().map(|c| loc(&c.name)).collect(),
        transitions: def
            .transition_uniforms
            .iter()
            .map(|t| loc(&t.name))
            .collect(),
        extras: extras.iter().map(|(name, ty)| (loc(name), *ty)).collect(),
        samplers,
        alias_units,
        program,
    };
    log::debug!(
        "pass {pass}: program {how} in {:.1} ms, samplers {:.1} ms, uniform lookups {:.1} ms ({} lookups)",
        obtained,
        sampler_lookups_done - obtained,
        began.ms() - sampler_lookups_done,
        lookups.get()
    );
    Ok(compiled)
}

/// A stopwatch for the debug timings and the step budget of a build. It
/// reads nothing in a browser, which has no clock: there every time is zero
/// (the player reads the clock only through `gl::prime::now`).
#[derive(Clone, Copy)]
struct Watch(Option<std::time::Instant>);

impl Watch {
    fn start() -> Self {
        Self(crate::gl::prime::now())
    }

    /// Milliseconds since it started.
    fn ms(&self) -> f64 {
        self.0.map_or(0.0, |at| at.elapsed().as_secs_f64() * 1000.0)
    }
}

/// Times the steps of building a player, for one debug line (G-15, D1117).
struct Lap {
    watch: Watch,
    last: f64,
    steps: Vec<(&'static str, f64)>,
}

impl Lap {
    fn start() -> Self {
        Self {
            watch: Watch::start(),
            last: 0.0,
            steps: Vec::new(),
        }
    }

    /// A step starts now: what it took is what [`Self::mark`] finds since.
    fn resume(&mut self) {
        self.last = self.watch.ms();
    }

    /// Adds the time since the last mark to `step`'s total.
    fn mark(&mut self, step: &'static str) {
        let now = self.watch.ms();
        let took = now - self.last;
        self.last = now;
        match self.steps.iter_mut().find(|(name, _)| *name == step) {
            Some((_, total)) => *total += took,
            None => self.steps.push((step, took)),
        }
    }

    fn report(&self, title: &str) {
        if self.steps.is_empty() || !log::log_enabled!(log::Level::Debug) {
            return;
        }
        let parts: Vec<String> = self
            .steps
            .iter()
            .map(|(step, ms)| format!("{step} {ms:.1}"))
            .collect();
        log::debug!("{title}: player assembled (ms): {}", parts.join(", "));
    }
}

/// A driver log with user-code locations rewritten as `file:N`, `file`
/// being the pass's shader (`main.glsl`, or its `PASS_SOURCES` entry), or
/// `file:N:C` when the driver gives a column (Mesa does). The column is put
/// back on the user's line, since the assembler's rewrites move columns
/// but never lines ([`assemble::original_column`]); it is left out when
/// either line cannot be found.
fn describe_log(log: &str, fragment: Fragment<'_>) -> String {
    let file = fragment.file;
    log.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| match assemble::map_error_line(line) {
            Some(ErrorSite::User(n)) => match user_column(line, n, fragment) {
                Some(column) => format!("{file}:{n}:{column}: {}", line.trim()),
                None => format!("{file}:{n}: {}", line.trim()),
            },
            Some(ErrorSite::Generated) => format!("(generated): {}", line.trim()),
            None => line.trim().to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The column on the user's line `line` that the driver's log line points
/// at, when the driver names a column.
fn user_column(log_line: &str, line: u32, fragment: Fragment<'_>) -> Option<u32> {
    use assemble::source;
    let column = assemble::driver_column(log_line)?;
    let compiled = assemble::source_line(fragment.source, source::PREAMBLE, source::USER, line)?;
    let original = assemble::source_line(fragment.user_code, source::USER, source::USER, line)?;
    let column = assemble::compiled_column(compiled, column);
    Some(assemble::original_column(original, compiled, column))
}

/// Sampling state for a pass's wrap and filter settings.
pub(crate) fn sampling_for(wrap: Wrap, filter: Filter) -> Sampling {
    let wrap = match wrap {
        Wrap::Repeat => glow::REPEAT,
        Wrap::Clamp => glow::CLAMP_TO_EDGE,
        Wrap::Mirror => glow::MIRRORED_REPEAT,
    };
    let (min, mag) = match filter {
        Filter::Linear => (glow::LINEAR, glow::LINEAR),
        Filter::Nearest => (glow::NEAREST, glow::NEAREST),
        Filter::Mipmap => (glow::LINEAR_MIPMAP_LINEAR, glow::LINEAR),
    };
    Sampling { wrap, min, mag }
}

/// A cleared render target.
fn new_target(
    gl: &Gl,
    size: [i32; 2],
    format: Format,
    sampling: Sampling,
) -> Result<Target, String> {
    let began = Watch::start();
    // A chain generated from a target just cleared to zero is all zero, so
    // it is allocated as zeros instead: the generate call cost 34 to 46 ms
    // on the T480 for a 1920x1080 target, and the player makes the real
    // chain after each frame's draw (D1118).
    let mips = sampling.min == glow::LINEAR_MIPMAP_LINEAR;
    let texture = if mips {
        gl.texture_2d_zero_mipped(size[0], size[1], format, sampling)?
    } else {
        gl.texture_2d(size[0], size[1], format, sampling, None)?
    };
    let fbo = gl.framebuffer(&texture)?;
    let allocated = began.ms();
    // Passes start at vec4(0): GL leaves new storage undefined.
    gl.bind_framebuffer(Some(&fbo));
    gl.viewport(size[0], size[1]);
    gl.clear([0.0; 4]);
    gl.bind_framebuffer(None);
    let cleared = began.ms();
    log::debug!(
        "target {}x{} {format:?}: allocate {:.1} ms{}, clear {:.1} ms",
        size[0],
        size[1],
        allocated,
        if mips {
            " (with its zero mip levels)"
        } else {
            ""
        },
        cleared - allocated,
    );
    Ok(Target { texture, fbo })
}

/// Width of the silent `syn_Spectrum` a scene starts with: Synesthesia's
/// 1024 (D269), so a scene that `texelFetch`es by that count stays in range
/// before audio arrives, and the analyser's first upload reallocates nothing.
const SILENT_SPECTRUM_WIDTH: i32 = 1024;

/// Width of the silent `syn_LevelTrail` a scene starts with, the analyser's
/// default trail length.
const SILENT_TRAIL_WIDTH: i32 = 256;

/// A silent audio data texture `width` texels wide, in the shape the
/// context's dialect declared it: 1D on desktop GL, 2D one texel tall on
/// GLES, which has no `sampler1D`.
fn audio_texture(gl: &Gl, caps: &Caps, width: i32) -> Result<Texture, String> {
    let zeros = vec![0_u8; width.max(1) as usize * 4];
    if caps.has_1d_textures {
        gl.texture_1d(width, Format::Rgba8, Some(&zeros))
    } else {
        gl.texture_2d(
            width,
            1,
            Format::Rgba8,
            Sampling::LINEAR_CLAMP,
            Some(&zeros),
        )
    }
}

/// A `0..1` channel as a byte; NaN reads as zero.
fn quantise(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Decodes an image file into a texture. By default the bottom row comes
/// first so `_uv` reads it upright; the scene can turn that off.
fn decode_image(path: &Path, def: &ImageDef) -> Result<image::RgbaImage, String> {
    let opened =
        crate::assets::decode_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(if def.vflip { opened.flipv() } else { opened }.into_rgba8())
}

/// Uploads a decoded `IMAGES` picture the way `def` asks: flipped if it
/// says so, with its wrap and filter, mipmapped for `mipmap`. The path a
/// picture from the browser takes.
fn upload_image(
    gl: &Gl,
    opened: image::DynamicImage,
    def: &ImageDef,
) -> Result<Texture, PlayerError> {
    let decoded = if def.vflip { opened.flipv() } else { opened }.into_rgba8();
    upload_rgba(gl, &decoded, def)
}

/// Uploads pixels already flipped as `def` asks, with its wrap and filter,
/// mipmapped for `mipmap`: all that is left for the render thread (G-10).
fn upload_rgba(
    gl: &Gl,
    decoded: &image::RgbaImage,
    def: &ImageDef,
) -> Result<Texture, PlayerError> {
    let (w, h) = decoded.dimensions();
    let sampling = sampling_for(def.wrap, def.filter);
    if def.filter != Filter::Mipmap {
        return gl
            .texture_2d(
                w as i32,
                h as i32,
                Format::Rgba8,
                sampling,
                Some(decoded.as_raw()),
            )
            .map_err(PlayerError::Resource);
    }
    // The same chain the staged path sends, cut the same way, so a picture
    // looks alike whichever way it arrived (the page's and the folder's).
    let mips = mip_chain(decoded);
    let texture = gl
        .texture_2d_mipped(w as i32, h as i32, Format::Rgba8, sampling)
        .map_err(PlayerError::Resource)?;
    for (level, image) in std::iter::once(decoded).chain(&mips).enumerate() {
        gl.upload_level_rows(
            &texture,
            level as u32,
            0,
            image.height() as i32,
            image.as_raw(),
        )
        .map_err(PlayerError::Resource)?;
    }
    Ok(texture)
}

/// Width of Shadertoy's audio texture (rows: spectrum, waveform).
const SHADERTOY_AUDIO_WIDTH: usize = 512;

/// The Shadertoy audio texture: 512x2 when a shader reads it, 1x2
/// otherwise, holding silence (zero spectrum, waveform at 128).
fn shadertoy_audio_texture(gl: &Gl, wanted: bool) -> Result<Texture, String> {
    let width = if wanted { SHADERTOY_AUDIO_WIDTH } else { 1 };
    let mut silence = vec![0_u8; width * 2];
    if let Some(wave_row) = silence.get_mut(width..) {
        wave_row.fill(128);
    }
    gl.texture_2d(
        width as i32,
        2,
        Format::R8,
        Sampling::LINEAR_CLAMP,
        Some(&silence),
    )
}

/// Channel `channel` of `texels` at column `i` of a 512-column row,
/// interpolating linearly between neighbouring texels.
fn resample(texels: &[[f32; 4]], i: usize, channel: usize) -> f32 {
    let last = texels.len().saturating_sub(1);
    let position = (i as f32 + 0.5) / SHADERTOY_AUDIO_WIDTH as f32 * texels.len() as f32 - 0.5;
    let position = position.clamp(0.0, last as f32);
    let low = position.floor() as usize;
    let high = (low + 1).min(last);
    let at = |index: usize| texels.get(index).and_then(|t| t.get(channel)).copied();
    let t = position - low as f32;
    at(low).unwrap_or(0.0) * (1.0 - t) + at(high).unwrap_or(0.0) * t
}

/// Converts the raw-FFT channel (-100 to -20 dB) to Shadertoy's texture
/// scale (-100 to -30 dB, with the browser analyser's 6 dB lower scaling).
fn shadertoy_level(raw: f32) -> f32 {
    ((raw * 80.0 - 6.0206) / 70.0).clamp(0.0, 1.0)
}

/// `strobe_Date` from the wall clock, in UTC.
fn wall_clock_date() -> [f32; 4] {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64());
    strobe_scene::date::from_unix_seconds(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The levels of a `width` x `height` picture, as the decoder cuts them.
    fn levels(width: u32, height: u32) -> Vec<(u32, u32)> {
        let mut all = vec![(width, height)];
        while let Some(&(w, h)) = all.last() {
            if w <= 1 && h <= 1 {
                break;
            }
            all.push(((w / 2).max(1), (h / 2).max(1)));
        }
        all
    }

    /// Plays the host's frames against the staging state: the decoder is
    /// done from frame `decoded_at` on (before it a staging call sends
    /// nothing, as `stage_pictures` returns at once), and every frame calls
    /// it with `budget`. Returns the bytes each frame sent and how often a
    /// texel went up.
    fn play(dims: &[(u32, u32)], budget: usize, decoded_at: usize) -> (Vec<usize>, Vec<Vec<u8>>) {
        let mut seen: Vec<Vec<u8>> = dims
            .iter()
            .map(|&(w, h)| vec![0; w as usize * h as usize])
            .collect();
        let (mut level, mut rows_done) = (0_u32, 0_u32);
        let mut per_frame = Vec::new();
        for frame in 0..100_000 {
            let mut sent = 0;
            if frame >= decoded_at {
                let mut left = budget;
                loop {
                    let band = next_band(&mut level, &mut rows_done, left, |n| {
                        dims.get(n as usize).copied()
                    });
                    let Band::Send {
                        level: at,
                        first,
                        rows,
                    } = band
                    else {
                        break;
                    };
                    let (w, _) = dims.get(at as usize).copied().unwrap_or((1, 1));
                    let bytes = rows as usize * w as usize * 4;
                    for row in first..first + rows {
                        if let Some(texels) = seen.get_mut(at as usize) {
                            for x in 0..w {
                                if let Some(count) = texels.get_mut((row * w + x) as usize) {
                                    *count = count.saturating_add(1);
                                }
                            }
                        }
                    }
                    rows_done += rows;
                    left = left.saturating_sub(bytes);
                    sent += bytes;
                }
            }
            per_frame.push(sent);
            if level as usize >= dims.len() {
                break;
            }
        }
        (per_frame, seen)
    }

    #[test]
    fn the_settle_begins_after_the_last_program_of_the_scene_was_taken() -> anyhow::Result<()> {
        let Some(begun) = crate::gl::prime::now() else {
            return Ok(());
        };
        let at = |secs| begun + std::time::Duration::from_secs(secs);
        let mut clock = Clock { begun, taken: None };
        clock.took(at(5), 2);
        clock.took(at(6), 1);
        assert_eq!(clock.build(), None, "one is still with the driver");
        assert!(
            !clock.settled(at(600), Settle::Asked),
            "however long ago they were linked"
        );
        clock.took(at(10), 0);
        assert_eq!(
            clock.build(),
            Some(std::time::Duration::from_secs(10)),
            "all"
        );
        assert!(
            !clock.settled(at(11), Settle::Asked),
            "a second after the last"
        );
        assert!(
            clock.settled(at(12), Settle::Asked),
            "a fifth of the ten after it"
        );
        assert!(
            !clock.settled(at(19), Settle::Ahead) && clock.settled(at(20), Settle::Ahead),
            "as long again, with nobody waiting"
        );
        Ok(())
    }

    #[test]
    fn a_scene_asked_for_settles_a_fifth_longer_and_one_to_two_seconds() {
        let ms = std::time::Duration::from_millis;
        let asked_settle = |took| settle_time(Settle::Asked, took);
        // The last two are what it had to go on after the wait there was
        // then, 67 and 273 ms (T480, c27b291a).
        for (link, held) in [
            (9077, 289),
            (6095, 867),
            (3200, 240),
            (335, 67 + 134),
            (1367, 273 + 64),
        ] {
            assert!(
                asked_settle(ms(link)) > ms(held),
                "{link} ms of linking held a first draw {held} ms (D1178)"
            );
        }
        assert_eq!(asked_settle(ms(60_000)), ms(2000), "nobody waits long");
        assert_eq!(asked_settle(ms(0)), ms(0), "nothing was built");
        assert_eq!(
            settle_time(Settle::Ahead, ms(335)),
            ms(5000),
            "a scene built ahead waits as the library's do"
        );
    }

    #[test]
    fn the_player_reads_no_clock_directly_because_a_browser_has_none() {
        // The standard clock panics on wasm32-unknown-unknown, and the player runs
        // there (strobe-web): a timing goes through `gl::prime::now`, which
        // returns None in a browser. The pattern is built in two halves so
        // this test's own text does not match it.
        let pattern = format!("{}::{}", "Instant", "now");
        let source = include_str!("player.rs");
        let hits = source.matches(pattern.as_str()).count();
        assert_eq!(
            hits, 0,
            "player.rs reads the clock {hits} times; use crate::gl::prime::now"
        );
    }

    #[test]
    fn no_frame_sends_more_than_a_budget_whenever_the_decoder_finishes() {
        // G-10: a frame sends at most its budget plus less than one row,
        // each texel goes up exactly once, whatever the picture's shape, the
        // budget, and the frame the decoder finishes on.
        for (width, height) in [(4096, 4096), (300, 200), (7, 1), (1, 9), (64, 64)] {
            let dims = levels(width, height);
            let widest_row = width as usize * 4;
            for budget in [1, 7, 4096, 65_536, 1 << 20, 1 << 22] {
                if width * height > 1 << 20 && budget < 4096 {
                    continue;
                }
                for decoded_at in [0, 1, 2, 5, 40] {
                    let (per_frame, seen) = play(&dims, budget, decoded_at);
                    for (frame, sent) in per_frame.iter().enumerate() {
                        assert!(
                            *sent < budget + widest_row,
                            "{width}x{height}, budget {budget}, decoded at {decoded_at}: \\
                             frame {frame} sent {sent}"
                        );
                        assert!(
                            frame >= decoded_at || *sent == 0,
                            "nothing goes up before the decoder is done"
                        );
                    }
                    assert!(
                        seen.iter().flatten().all(|count| *count == 1),
                        "{width}x{height}, budget {budget}: every texel of every level once"
                    );
                }
            }
        }
    }

    /// D1158 changes no scene Strobe ships: at 4K every pass has the size it
    /// had, which is what it asks for up to the driver's limit.
    #[test]
    fn the_shared_budget_leaves_every_shipped_scene_as_it_was() -> anyhow::Result<()> {
        let library = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenes");
        let mut passes = 0;
        for dir in strobe_scene::load::scan(&library)? {
            let def = SceneFolder::load(&dir)?.def;
            for render in [[640, 360], [1920, 1080], [3840, 2160]] {
                assert_eq!(
                    oversize_share(&def, render, 16_384),
                    1.0,
                    "{} at {render:?}",
                    def.title
                );
                passes += def.passes.len();
            }
        }
        assert!(passes > 100, "the library was read: {passes} passes");
        Ok(())
    }

    #[test]
    fn an_oversized_pass_is_shrunk_to_the_budget_and_never_below_the_picture() -> anyhow::Result<()>
    {
        let scene = |passes: &str| SceneDef::parse(&format!(r#"{{"PASSES": [{passes}]}}"#), "s");
        let total = |def: &SceneDef, render: [i32; 2]| -> (u64, Vec<[i32; 2]>) {
            let share = oversize_share(def, render, 16_384);
            let sizes: Vec<[i32; 2]> = def
                .passes
                .iter()
                .take(def.final_pass())
                .map(|pass| pass_size(pass, render, 16_384, share))
                .collect();
            let bytes = def
                .passes
                .iter()
                .zip(&sizes)
                .map(|(pass, size)| pass_bytes(pass, *size))
                .sum();
            (bytes, sizes)
        };
        let huge = scene(r#"{"TARGET": "a", "WIDTH": "$WIDTH*100", "HEIGHT": "$HEIGHT*100"}"#)?;
        for render in [[640, 360], [1920, 1080], [3840, 2160]] {
            let (bytes, sizes) = total(&huge, render);
            assert!(
                bytes <= MAX_FIXED_TARGET_BYTES && bytes > MAX_FIXED_TARGET_BYTES * 9 / 10,
                "{render:?}: {sizes:?} is {} MiB, just inside",
                bytes >> 20
            );
        }
        // Beside a literal pass that takes most of it, only the rest is left.
        let shared = scene(
            r#"{"TARGET": "a", "WIDTH": "$WIDTH*8", "HEIGHT": "$HEIGHT*8"},
               {"TARGET": "b", "WIDTH": 10000, "HEIGHT": 10000}"#,
        )?;
        let (bytes, sizes) = total(&shared, [1280, 720]);
        assert!(bytes <= MAX_FIXED_TARGET_BYTES, "together: {sizes:?}");
        assert_eq!(sizes.get(1), Some(&[10_000, 10_000]), "the literal is kept");
        // Many passes at an output so large that nothing extra fits still get
        // the output's size, which every scene may have.
        let many = scene(
            &(0..8)
                .map(|i| {
                    format!(r#"{{"TARGET": "p{i}", "WIDTH": "$WIDTH*2", "FULL_PRECISION": true}}"#)
                })
                .collect::<Vec<_>>()
                .join(","),
        )?;
        let (_, sizes) = total(&many, [7680, 4320]);
        assert!(
            sizes.iter().all(|size| *size == [7680, 4320]),
            "never smaller than the picture: {sizes:?}"
        );
        // A pass that fits is exactly what it was, and so are its neighbours.
        let fine = scene(r#"{"TARGET": "a", "WIDTH": "$WIDTH*2", "HEIGHT": "$HEIGHT/3"}"#)?;
        assert_eq!(
            total(&fine, [1920, 1080]).1,
            [[3840, 360]],
            "untouched when it fits"
        );
        Ok(())
    }
}

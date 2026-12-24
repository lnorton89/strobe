// ============================================================================
// Module:       strobe_bench::deck
// Description:  `--deck <scene> --stage <scene> --mix <0..1>`: what the
//               staged deck costs a frame (U-32, U-33): the live scene
//               alone against the live scene, the staged scene and the
//               compositor's mix of the two.
//
// Dependencies: anyhow; strobe-gfx (player, compositor, Gl), strobe-scene
//               (scene folders, controls, synthetic audio)
// ============================================================================

//! The staged deck's cost on a real driver (backlog U-32, U-33).
//!
//! Both scenes render at `--size`, as the deck renders the staged scene at
//! the live size while the fader is off 0. Each row runs [`FRAMES`] frames
//! after [`WARMUP`] untimed ones, with a `glFinish` per frame (as the scene
//! bench does), and keeps the mean and the 95th percentile:
//!
//! 1. The live scene alone.
//! 2. The live scene, the staged scene and one compositor draw at `--mix`,
//!    once for the crossfade and once for each layer (D1325).
//!
//! The difference is what moving the fader costs a frame.

use anyhow::{Result, anyhow};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;
use strobe_gfx::gl::Gl;
use strobe_gfx::{
    AudioTextures, Blend, Caps, Compositor, FrameInputs, Layer, Mouse, Options, ScenePlayer,
};
use strobe_scene::SceneFolder;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::ControlBank;

/// Timed frames per row.
const FRAMES: usize = 300;

/// Untimed frames before each row.
const WARMUP: usize = 60;

/// The audio texture sizes the app uses (D269).
const SPECTRUM_TEXELS: usize = 1024;
const TRAIL_TEXELS: usize = 256;
const TRAIL_SECONDS: f32 = 4.0;

/// A scene loaded and ready to render.
struct Loaded {
    player: ScenePlayer,
    controls: ControlBank,
    transitions: Vec<f32>,
}

/// Finds the scene folder whose name contains `name` in `library`.
fn find(library: &Path, name: &str) -> Result<PathBuf> {
    strobe_scene::load::scan(library)?
        .into_iter()
        .find(|dir| {
            dir.file_name()
                .is_some_and(|file| file.to_string_lossy().contains(name))
        })
        .ok_or_else(|| anyhow!("no scene matching \"{name}\" in {}", library.display()))
}

fn load(gl: &Gl, caps: &Caps, dir: &Path, size: [i32; 2], options: Options) -> Result<Loaded> {
    let scene = SceneFolder::load(dir)?;
    let controls = ControlBank::new(scene.def.controls.clone())?;
    let transitions = scene
        .def
        .transition_uniforms
        .iter()
        .map(|t| t.initial)
        .collect();
    let pending = ScenePlayer::begin(gl, caps, &scene, size, options, &[])
        .map_err(|e| anyhow!("{}: {e}", dir.display()))?;
    while !pending.ready(gl) {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let player = pending
        .finish(gl, caps)
        .map_err(|e| anyhow!("{}: {e}", dir.display()))?;
    Ok(Loaded {
        player,
        controls,
        transitions,
    })
}

/// Mean and 95th percentile of `times`, milliseconds.
fn summary(mut times: Vec<f64>) -> (f64, f64) {
    times.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / times.len().max(1) as f64;
    let rank = ((times.len() as f64) * 0.95).ceil() as usize;
    let p95 = times
        .get(rank.saturating_sub(1))
        .copied()
        .unwrap_or_default();
    (mean, p95)
}

/// What to time.
pub(crate) struct Params<'a> {
    /// The folder of scene folders.
    pub library: &'a Path,
    /// A name fragment of the live scene.
    pub live: &'a str,
    /// A name fragment of the staged scene.
    pub staged: &'a str,
    /// The fader position.
    pub mix: f32,
    /// The render size.
    pub size: [i32; 2],
    /// The scene options.
    pub options: Options,
}

/// What a row draws on top of the live scene.
#[derive(Clone, Copy)]
enum Row {
    Alone,
    Crossfade,
    Layer(Layer),
}

/// Runs the rows and returns the report, and whether no GL error was
/// raised.
pub(crate) fn run(
    gl: &Gl,
    caps: &Caps,
    context: &str,
    params: &Params<'_>,
) -> Result<(String, bool)> {
    let Params {
        library,
        live: live_name,
        staged: staged_name,
        mix,
        size,
        options,
    } = *params;
    gl.clear_errors();
    let mut live = load(gl, caps, &find(library, live_name)?, size, options)?;
    let mut staged = load(gl, caps, &find(library, staged_name)?, size, options)?;
    let mut mixer = Compositor::new(gl, caps, size).map_err(|e| anyhow!("the compositor: {e}"))?;
    mixer
        .prepare_layers()
        .map_err(|e| anyhow!("the layers: {e}"))?;
    let mut audio = vec![0.0; SCALARS.len()];
    let mut spectrum = vec![[0.0_f32; 4]; SPECTRUM_TEXELS];
    let mut trail = vec![[0.0_f32; 4]; TRAIL_TEXELS];
    let dt = 1.0 / 60.0;

    let mut rows = Vec::new();
    for (label, row) in [
        ("Live scene alone", Row::Alone),
        ("Live + staged + compositor mix", Row::Crossfade),
        ("The same, Screen", Row::Layer(Layer::Screen)),
        ("The same, Add", Row::Layer(Layer::Add)),
        ("The same, Multiply", Row::Layer(Layer::Multiply)),
        ("The same, Mask", Row::Layer(Layer::Mask)),
    ] {
        let with_staged = !matches!(row, Row::Alone);
        let mut times = Vec::with_capacity(FRAMES);
        for frame in 0..(WARMUP + FRAMES) {
            let time = 2.0 + frame as f32 * dt;
            strobe_scene::synthetic::fill(time, &mut audio);
            strobe_scene::synthetic::fill_textures(time, &mut spectrum, &mut trail, TRAIL_SECONDS);
            live.controls.tick(dt);
            staged.controls.tick(dt);
            let textures = AudioTextures {
                spectrum: &spectrum,
                level_trail: &trail,
                shadertoy: None,
            };
            let start = Instant::now();
            for (scene, on) in [(&mut live, true), (&mut staged, with_staged)] {
                if !on {
                    continue;
                }
                scene.player.upload_audio(&textures);
                scene.player.render(&FrameInputs {
                    time,
                    frame: frame as u64,
                    mouse: Mouse::default(),
                    audio: &audio,
                    controls: &scene.controls,
                    transitions: &scene.transitions,
                });
            }
            let (from, to) = (live.player.output_texture(), staged.player.output_texture());
            match row {
                Row::Alone => {}
                Row::Crossfade => mixer.render(from, to, Blend::Crossfade, mix),
                Row::Layer(layer) => mixer.render_layer(from, to, layer, mix, [1.0, 0.0]),
            }
            gl.finish();
            if frame >= WARMUP {
                times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        rows.push((label, summary(times)));
    }

    let [width, height] = size;
    let mut report = String::new();
    writeln!(report, "# Staged deck cost at {width}x{height}\n")?;
    writeln!(report, "Context: {context}\n")?;
    writeln!(
        report,
        "Live `{live_name}`, staged `{staged_name}`, mix {mix}. {FRAMES} frames a row after \
         {WARMUP} untimed, a `glFinish` per frame; ms per frame.\n"
    )?;
    writeln!(report, "| Row | mean | p95 |")?;
    writeln!(report, "|---|---:|---:|")?;
    for (label, (mean, p95)) in &rows {
        writeln!(report, "| {label} | {mean:.3} | {p95:.3} |")?;
    }
    if let [(_, (alone, _)), (_, (both, _)), ..] = rows.as_slice() {
        writeln!(
            report,
            "\nThe deck adds {:.3} ms a frame ({:.2}x the live scene alone).",
            both - alone,
            both / alone.max(f64::EPSILON)
        )?;
    }
    let error = gl.error();
    if let Some(code) = error {
        gl.clear_errors();
        writeln!(report, "\nGL error 0x{code:x} after the run.")?;
    }
    Ok((report, error.is_none()))
}

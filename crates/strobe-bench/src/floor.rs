// ============================================================================
// Module:       strobe_bench::floor
// Description:  `--floor`: what a frame costs before any scene work, split
//               into the driver round trip, the audio texture upload and the
//               cheapest scene's own frame, with and without the per-frame
//               `glFinish` the bench uses.
//
// Dependencies: anyhow; strobe-gfx (player, Gl), strobe-scene (controls,
//               synthetic audio)
// ============================================================================

//! The frame's fixed cost on a real driver (backlog G-16).
//!
//! The T480 spends 3 to 4 ms a frame on the cheapest scene in the library,
//! and the scene tables cannot say where it goes. Each row here times one
//! part of that frame on the same context, [`FRAMES`] times, keeping the
//! faster of two runs so the first row does not carry the driver's warm-up:
//!
//! 1. `glFinish` with nothing queued: the driver's round trip.
//! 2. The audio textures' upload alone, as the bench and the app do it
//!    every frame, for a scene that samples them.
//! 3. The cheapest scene (one constant colour) at 16x16, queued with a single
//!    `glFinish` at the end: what each frame costs when the picture's size
//!    is nothing.
//! 4. The same at `--size`: the same, plus the fill of the target.
//! 5. The 16x16 scene with a `glFinish` after every frame, as `--frames`
//!    times a scene: the synchronisation each sample pays.
//! 6. The same at `--size`.
//! 7. Rows 2 and 6 together, with a scene that samples both audio textures
//!    (the player uploads them only for such a scene): the bench's frame.
//!
//! The differences are the split: row 1 is the sync; row 5 less row 3 is the
//! wait for the GPU to drain; row 6 less row 5 is the picture's own size;
//! row 2 is the audio. Nothing is swapped or presented here (the bench's
//! context never swaps), so the swap and the compositor are not in these
//! numbers: `cargo xtask perfrun` measures the app's frame with them.

use anyhow::{Result, anyhow};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Instant;
use strobe_gfx::gl::Gl;
use strobe_gfx::{AudioTextures, Caps, FrameInputs, Mouse, Options, ScenePlayer};
use strobe_scene::SceneFolder;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::ControlBank;
use strobe_scene::scene::SceneDef;

/// Timed repeats per row.
const FRAMES: u32 = 300;

/// Untimed repeats before each run.
const WARMUP: u32 = 60;

/// The size at which a picture costs next to nothing.
const TINY: [i32; 2] = [16, 16];

/// The app's audio texture layout (`strobe-audio`'s default, D269).
const SPECTRUM_TEXELS: usize = 1024;
const TRAIL_TEXELS: usize = 256;
const TRAIL_SECONDS: f32 = 4.0;

/// The cheapest scene there is: one constant colour.
const CHEAPEST: &str = "vec4 renderMain() { return vec4(0.25, 0.25, 0.5, 1.0); }";

/// A scene that samples both audio textures, so the player uploads them:
/// it only does for a scene whose shader reads them. The spectrum is read
/// through a macro, as the library's scenes do, because it is a 1D texture
/// on desktop GL and a one-texel-high 2D one on ANGLE.
const LISTENING: &str = "\
#ifdef GL_ES
#define SPEC(x) texture(syn_Spectrum, vec2(x, 0.5))
#define TRAIL(x) texture(syn_LevelTrail, vec2(x, 0.5))
#else
#define SPEC(x) texture(syn_Spectrum, x)
#define TRAIL(x) texture(syn_LevelTrail, x)
#endif
vec4 renderMain() { return vec4(SPEC(0.5).r, TRAIL(0.5).r, 0.5, 1.0); }";

/// A scene folder from the shader alone.
fn scene(shader: &str) -> Result<SceneFolder> {
    Ok(SceneFolder {
        dir: PathBuf::from("."),
        def: SceneDef::parse("{}", "floor")?,
        shader: shader.to_string(),
        pass_shaders: Vec::new(),
        script: None,
    })
}

/// The best of two runs of `FRAMES` calls of `call`, in ms a call, with a
/// `glFinish` after each call when `each`, and one at the end of the run.
fn time_row(gl: &Gl, each: bool, mut call: impl FnMut(u64)) -> f64 {
    let mut best = f64::INFINITY;
    let mut frame = 0_u64;
    for _ in 0..2 {
        for _ in 0..WARMUP {
            call(frame);
            frame += 1;
            if each {
                gl.finish();
            }
        }
        gl.finish();
        let start = Instant::now();
        for _ in 0..FRAMES {
            call(frame);
            frame += 1;
            if each {
                gl.finish();
            }
        }
        gl.finish();
        best = best.min(start.elapsed().as_secs_f64() * 1000.0 / f64::from(FRAMES));
    }
    best
}

/// Runs the rows and returns the report, and whether no GL error was
/// raised (the timings of a call the driver refused are not its cost).
pub(crate) fn run(gl: &Gl, caps: &Caps, context: &str, size: [i32; 2]) -> Result<(String, bool)> {
    gl.clear_errors();
    let cheapest = scene(CHEAPEST)?;
    let controls = ControlBank::new(Vec::new())?;
    let mut tiny = ScenePlayer::new(gl, caps, &cheapest, TINY, Options::default())
        .map_err(|e| anyhow!("the cheapest scene at {}x{}: {e}", TINY[0], TINY[1]))?;
    let mut full = ScenePlayer::new(gl, caps, &cheapest, size, Options::default())
        .map_err(|e| anyhow!("the cheapest scene at {}x{}: {e}", size[0], size[1]))?;

    let mut listening = ScenePlayer::new(gl, caps, &scene(LISTENING)?, size, Options::default())
        .map_err(|e| anyhow!("the audio scene at {}x{}: {e}", size[0], size[1]))?;
    let mut audio = vec![0.0; SCALARS.len()];
    let mut spectrum = vec![[0.0_f32; 4]; SPECTRUM_TEXELS];
    let mut level_trail = vec![[0.0_f32; 4]; TRAIL_TEXELS];
    strobe_scene::synthetic::fill(2.0, &mut audio);
    strobe_scene::synthetic::fill_textures(2.0, &mut spectrum, &mut level_trail, TRAIL_SECONDS);

    fn render(player: &mut ScenePlayer, controls: &ControlBank, audio: &[f32], frame: u64) {
        player.render(&FrameInputs {
            time: frame as f32 / 60.0,
            frame,
            mouse: Mouse::default(),
            audio,
            controls,
            transitions: &[],
        });
    }

    let idle = time_row(gl, false, |_| gl.finish());
    let upload = time_row(gl, false, |_| {
        listening.upload_audio(&AudioTextures {
            spectrum: &spectrum,
            level_trail: &level_trail,
            shadertoy: None,
        });
    });
    let tiny_queued = time_row(gl, false, |frame| {
        render(&mut tiny, &controls, &audio, frame)
    });
    let full_queued = time_row(gl, false, |frame| {
        render(&mut full, &controls, &audio, frame)
    });
    let tiny_synced = time_row(gl, true, |frame| {
        render(&mut tiny, &controls, &audio, frame)
    });
    let full_synced = time_row(gl, true, |frame| {
        render(&mut full, &controls, &audio, frame)
    });
    let whole = time_row(gl, true, |frame| {
        listening.upload_audio(&AudioTextures {
            spectrum: &spectrum,
            level_trail: &level_trail,
            shadertoy: None,
        });
        render(&mut listening, &controls, &audio, frame);
    });

    let [width, height] = size;
    let mut report = String::new();
    writeln!(report, "# Frame floor at {width}x{height}\n")?;
    writeln!(
        report,
        "{} | {} | {:?} | {context}\n",
        caps.info.renderer, caps.info.version, caps.dialect
    )?;
    writeln!(
        report,
        "{FRAMES} calls a row, the faster of two runs; ms per call. The scene is one constant \
         colour. Nothing is swapped here.\n"
    )?;
    writeln!(report, "| Row | ms per frame |")?;
    writeln!(report, "|---|---:|")?;
    for (label, ms) in [
        ("1. glFinish with nothing queued", idle),
        (
            "2. Audio textures' upload alone (a scene that samples them)",
            upload,
        ),
        ("3. Scene at 16x16, one glFinish at the end", tiny_queued),
        ("4. Scene at the size, one glFinish at the end", full_queued),
        ("5. Scene at 16x16, glFinish after every frame", tiny_synced),
        (
            "6. Scene at the size, glFinish after every frame",
            full_synced,
        ),
        (
            "7. Upload + a scene sampling both textures at the size, glFinish each (the bench's frame)",
            whole,
        ),
    ] {
        writeln!(report, "| {label} | {ms:.3} |")?;
    }
    writeln!(report, "\nThe split of row 7:\n")?;
    writeln!(report, "| Part | ms |")?;
    writeln!(report, "|---|---:|")?;
    writeln!(report, "| Driver round trip (row 1) | {idle:.3} |")?;
    writeln!(
        report,
        "| Queueing the frame's calls (row 3) | {tiny_queued:.3} |"
    )?;
    writeln!(
        report,
        "| Waiting for the GPU to drain each frame (row 5 less row 3) | {:.3} |",
        (tiny_synced - tiny_queued).max(0.0)
    )?;
    writeln!(
        report,
        "| The picture's own size (row 6 less row 5) | {:.3} |",
        (full_synced - tiny_synced).max(0.0)
    )?;
    writeln!(report, "| Audio textures (row 2) | {upload:.3} |")?;
    let error = gl.error();
    if let Some(code) = error {
        gl.clear_errors();
        writeln!(report, "\nGL error 0x{code:x} after the run.")?;
    }
    Ok((report, error.is_none()))
}

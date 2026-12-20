// ============================================================================
// Module:       strobe_bench::picture
// Description:  `--picture-load`: the frame gap while a scene with a
//               4096-square picture loads behind a playing one, staged in
//               bands and finished whole.
//
// Dependencies: anyhow, image; strobe-gfx (player, Gl), strobe-scene
//               (controls, scene definition)
// ============================================================================

//! The picture load's effect on the playing scene (backlog G-10).
//!
//! A scene that names a 4096-square picture is begun behind a scene that is
//! playing. Its pictures are decoded on a worker, then sent to the GPU either
//! in bands, [`PICTURE_UPLOAD_BUDGET`] bytes a frame, as the app does
//! (`PendingPlayer::stage_pictures`), or all at once in `finish`, as the first
//! cut did. Each frame here is the playing scene's draw, the load's step and a
//! `glFinish`, paced to 60 Hz; the report gives the playing scene's own frame
//! time and the longest and the number of long frames while the load goes on.

use anyhow::{Result, anyhow};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use strobe_gfx::gl::Gl;
use strobe_gfx::offscreen::Present;
use strobe_gfx::{Caps, FrameInputs, Mouse, Options, PICTURE_UPLOAD_BUDGET, ScenePlayer};
use strobe_scene::SceneFolder;
use strobe_scene::control::ControlBank;
use strobe_scene::scene::SceneDef;

/// The picture's side, in pixels.
const SIDE: u32 = 4096;

/// The frame the playing scene is drawn at before the load starts, and the
/// frames drawn with the load going (a cap: a load that has not finished by
/// then fails the run).
const STEADY_FRAMES: u32 = 120;

/// Frames of the new scene drawn after the load, for its first use.
const AFTER_FRAMES: u32 = 30;
const LOAD_FRAMES: u32 = 1200;

/// A frame this many times the steady median is a long one.
const LONG_FACTOR: f64 = 2.0;

/// A frame over this many ms gets a line saying which step it was.
const SLOW_FRAME_MS: f64 = 50.0;

/// The 60 Hz frame the loop is paced to.
const FRAME: Duration = Duration::from_micros(16_667);

const PLAYING: &str = "vec4 renderMain() { return vec4(0.5 + 0.5 * sin(TIME), 0.25, 0.5, 1.0); }";
const LOADING_NO_PICTURE: &str = "vec4 renderMain() { return vec4(_uv, 0.5, 1.0); }";
const LOADING: &str = "vec4 renderMain() { return vec4(texture(pic, _uv).rgb, 1.0); }";

/// One run's figures, in ms.
struct Run {
    steady_median: f64,
    load_median: f64,
    longest: f64,
    long_frames: u32,
    missed: u32,
    frames: u32,
    /// One line for each frame over [`SLOW_FRAME_MS`]: what it did.
    slow: Vec<String>,
    /// What starting the load cost before any frame of it: see [`measure`].
    setup: String,
    /// The new scene drawn for [`AFTER_FRAMES`] frames once loaded: the
    /// longest frame, in ms (its first use of the texture).
    after_longest: f64,
}

/// How the frames end and whether the driver is warmed up.
#[derive(Clone, Copy)]
pub(crate) struct Mode<'a> {
    /// `Some`: end each frame with the window's swap and no `glFinish`, as
    /// the app does; `None`: `glFinish`.
    pub(crate) present: Option<Present<'a>>,
    /// Draw a 1x1 scene after `begin` and one frame of the new scene after
    /// `finish`, timed apart, to see whether the driver's first-use work
    /// moves there.
    pub(crate) warm: bool,
}

/// A scene folder from its JSON and shader, in `dir`.
fn scene(dir: &Path, json: &str, shader: &str) -> Result<SceneFolder> {
    Ok(SceneFolder {
        dir: dir.to_path_buf(),
        def: SceneDef::parse(json, "picture-load")?,
        shader: shader.to_string(),
        pass_shaders: Vec::new(),
        script: None,
    })
}

/// A 4096-square JPEG with detail in it, so the decode is the real cost
/// (a flat picture compresses to nothing and decodes fast).
fn write_picture(path: &Path) -> Result<()> {
    let mut picture = image::RgbImage::new(SIDE, SIDE);
    let mut state = 0x9e37_79b9_u32;
    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (state >> 24) as u8 / 4;
        let ramp = ((x ^ y) & 0xff) as u8 / 2;
        *pixel = image::Rgb([
            ramp.saturating_add(noise),
            ((x / 16) & 0xff) as u8,
            ((y / 16) & 0xff) as u8,
        ]);
    }
    picture.save(path)?;
    Ok(())
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

/// Plays a scene, begins the picture scene behind it and steps the load
/// each frame, `banded` or whole, until it is finished.
fn measure(
    gl: &Gl,
    caps: &Caps,
    dir: &Path,
    size: [i32; 2],
    banded: bool,
    mode: Mode<'_>,
) -> Result<Run> {
    // How a frame ends: the window's swap if there is one, else a drain.
    let end_frame = || -> Result<()> {
        match mode.present {
            Some(present) => present().map_err(|e| anyhow!(e)),
            None => {
                gl.finish();
                Ok(())
            }
        }
    };
    let controls = ControlBank::new(Vec::new())?;
    let playing_scene = scene(dir, "{}", PLAYING)?;
    let mut playing = ScenePlayer::new(gl, caps, &playing_scene, size, Options::default())
        .map_err(|e| anyhow!("the playing scene: {e}"))?;
    let loading_scene = scene(
        dir,
        r#"{ "IMAGES": [ {"NAME": "pic", "PATH": "big.jpg", "FILTER": "mipmap"} ] }"#,
        LOADING,
    )?;
    let audio = vec![0.0; strobe_scene::audio::SCALARS.len()];
    let mut frame = 0_u64;
    let mut draw = |player: &mut ScenePlayer| {
        player.render(&FrameInputs {
            time: frame as f32 / 60.0,
            frame,
            mouse: Mouse::default(),
            audio: &audio,
            controls: &controls,
            transitions: &[],
        });
        frame += 1;
    };
    let mut steady = Vec::new();
    for _ in 0..STEADY_FRAMES {
        let start = Instant::now();
        draw(&mut playing);
        end_frame()?;
        steady.push(start.elapsed().as_secs_f64() * 1000.0);
        pace(start);
    }
    let steady_median = median(&mut steady);

    // What starting the load costs before its first frame, each with a
    // `glFinish` after it so work the driver queued shows as time here and
    // not in frame 0 (the T480's 500 ms): a scene with no picture (the
    // program link alone), then the picture scene's `begin`.
    let plain_scene = scene(dir, "{}", LOADING_NO_PICTURE)?;
    let at = Instant::now();
    let plain = ScenePlayer::begin(gl, caps, &plain_scene, size, Options::default(), &[])
        .map_err(|e| anyhow!("begin (no picture): {e}"))?;
    let plain_begin = ms_since(at);
    let at = Instant::now();
    gl.finish();
    let plain_drain = ms_since(at);
    let at = Instant::now();
    drop(plain);
    gl.finish();
    let plain_drop = ms_since(at);
    let at = Instant::now();
    let begun = ScenePlayer::begin(gl, caps, &loading_scene, size, Options::default(), &[])
        .map_err(|e| anyhow!("begin: {e}"))?;
    let begin_ms = ms_since(at);
    let at = Instant::now();
    gl.finish();
    let begin_drain = ms_since(at);
    let warm_ms = if mode.warm {
        let at = Instant::now();
        let tiny = scene(dir, "{}", LOADING_NO_PICTURE)?;
        let mut small = ScenePlayer::new(gl, caps, &tiny, [1, 1], Options::default())
            .map_err(|e| anyhow!("warm-up scene: {e}"))?;
        draw(&mut small);
        // The pixels are not wanted: reading one back is what makes the driver finish the draw.
        let _ = small.read_output();
        Some(ms_since(at))
    } else {
        None
    };
    let setup = format!(
        "begin with no picture {plain_begin:.1} ms, glFinish after it {plain_drain:.1} ms, \
         dropped {plain_drop:.1} ms; begin with the picture {begin_ms:.1} ms, glFinish after it \
         {begin_drain:.1} ms{}",
        warm_ms.map_or_else(String::new, |w| format!(
            "; warm-up draw and read of a 1x1 scene {w:.1} ms"
        ))
    );
    let mut pending = Some(begun);
    if let Some(work) = pending.as_mut() {
        work.trace_staging();
    }
    let ms = |from: Instant| from.elapsed().as_secs_f64() * 1000.0;
    let mut times = Vec::new();
    let mut slow = Vec::new();
    let mut finished = false;
    let mut shown: Option<ScenePlayer> = None;
    for number in 0..LOAD_FRAMES {
        let start = Instant::now();
        draw(&mut playing);
        let drawn = ms(start);
        let (mut ready_ms, mut stage_ms, mut finish_ms) = (None, None, None);
        let (mut events, mut left_at_finish) = (Vec::new(), None);
        if let Some(work) = pending.as_mut() {
            let at = Instant::now();
            let ready = work.ready(gl);
            ready_ms = Some(ms(at));
            if ready {
                let at = Instant::now();
                let done = if banded {
                    work.stage_pictures(gl, PICTURE_UPLOAD_BUDGET)
                } else {
                    true
                };
                stage_ms = Some(ms(at));
                events = work.take_staging_trace();
                if done && let Some(work) = pending.take() {
                    left_at_finish = Some(work.pictures_pending());
                    let at = Instant::now();
                    let mut player = work.finish(gl, caps).map_err(|e| anyhow!("finish: {e}"))?;
                    finish_ms = Some(ms(at));
                    if !player.take_asset_problems().is_empty() {
                        return Err(anyhow!("the picture did not load"));
                    }
                    finished = true;
                    shown = Some(player);
                }
            }
        }
        let before_finish_gl = Instant::now();
        end_frame()?;
        let drain = ms(before_finish_gl);
        let total = ms(start);
        if total > SLOW_FRAME_MS {
            let mut line = format!(
                "frame {number}: {total:.1} ms = draw {drawn:.1}, ready {}, stage {}, \
                 finish {}, glFinish {drain:.1}",
                fmt_ms(ready_ms),
                fmt_ms(stage_ms),
                fmt_ms(finish_ms)
            );
            if let Some(left) = left_at_finish {
                let _ = write!(line, ", pictures pending at finish: {left}");
            }
            if stage_ms.is_none() {
                line.push_str(" (no staging call this frame, so no staging steps)");
            }
            for event in &events {
                let _ = write!(
                    line,
                    "; {} L{} {} rows {} B {:.1} ms",
                    event.what,
                    event.level,
                    event.rows,
                    event.bytes,
                    event.micros as f64 / 1000.0
                );
            }
            slow.push(line);
        }
        times.push(total);
        pace(start);
        if finished {
            break;
        }
    }
    if !finished {
        return Err(anyhow!(
            "the picture was not finished in {LOAD_FRAMES} frames"
        ));
    }
    // The new scene is on screen now: its first frames use the picture.
    let mut after_longest = 0.0_f64;
    let mut warm_frame = None;
    if let Some(player) = shown.as_mut() {
        if mode.warm {
            let at = Instant::now();
            draw(player);
            end_frame()?;
            warm_frame = Some(ms_since(at));
            pace(at);
        }
        for number in 0..AFTER_FRAMES {
            let start = Instant::now();
            draw(player);
            end_frame()?;
            let total = ms(start);
            after_longest = after_longest.max(total);
            if total > SLOW_FRAME_MS {
                slow.push(format!(
                    "after the load, frame {number} of the new scene: {total:.1} ms (its first use of the picture)"
                ));
            }
            pace(start);
        }
    }
    let setup = match warm_frame {
        Some(w) => format!("{setup}; warm frame of the new scene {w:.1} ms"),
        None => setup,
    };
    let longest = times.iter().copied().fold(0.0, f64::max);
    let limit = steady_median * LONG_FACTOR;
    let long_frames = u32::try_from(times.iter().filter(|t| **t > limit).count())?;
    let budget = FRAME.as_secs_f64() * 1000.0;
    let missed = u32::try_from(times.iter().filter(|t| **t > budget).count())?;
    let frames = u32::try_from(times.len())?;
    Ok(Run {
        steady_median,
        load_median: median(&mut times),
        longest,
        long_frames,
        missed,
        frames,
        slow,
        setup,
        after_longest,
    })
}

/// Milliseconds since `from`.
fn ms_since(from: Instant) -> f64 {
    from.elapsed().as_secs_f64() * 1000.0
}

/// A step's time for a line, or a dash when it did not run this frame.
fn fmt_ms(value: Option<f64>) -> String {
    value.map_or_else(|| "-".to_string(), |v| format!("{v:.1}"))
}

/// Sleeps out the rest of a 60 Hz frame.
fn pace(start: Instant) {
    if let Some(rest) = FRAME.checked_sub(start.elapsed()) {
        std::thread::sleep(rest);
    }
}

/// Runs both loads and returns the report, and whether no GL error was raised.
pub(crate) fn run(
    gl: &Gl,
    caps: &Caps,
    context: &str,
    size: [i32; 2],
    out: &Path,
    mode: Mode<'_>,
) -> Result<(String, bool)> {
    gl.clear_errors();
    let dir: PathBuf = out.join("picture-load");
    std::fs::create_dir_all(&dir)?;
    let started = Instant::now();
    write_picture(&dir.join("big.jpg"))?;
    let written = started.elapsed();
    let banded = measure(gl, caps, &dir, size, true, mode)?;
    let whole = measure(gl, caps, &dir, size, false, mode)?;

    let [width, height] = size;
    let mut report = String::new();
    writeln!(
        report,
        "# Picture load behind a playing scene, {width}x{height}\n"
    )?;
    writeln!(
        report,
        "{} | {} | {:?} | {context}\n",
        caps.info.renderer, caps.info.version, caps.dialect
    )?;
    writeln!(
        report,
        "A cheap scene plays at 60 Hz ({STEADY_FRAMES} frames), then a scene naming a {SIDE}x{SIDE} \
         JPEG (mipmapped; written in {:.1} s) is begun behind it. Ms a frame, each frame the \
         playing scene's draw, the load's step and {}. A long frame is over \
         {LONG_FACTOR}x the steady median.\n",
        written.as_secs_f64(),
        if mode.present.is_some() {
            "the window's swap (no `glFinish`)"
        } else {
            "a `glFinish`"
        }
    )?;
    writeln!(
        report,
        "| Upload | Steady median | Median while loading | Longest frame | Long frames | Over 16.7 ms | Frames loading |"
    )?;
    writeln!(report, "|---|---:|---:|---:|---:|---:|---:|")?;
    for (label, run) in [
        ("In bands (`stage_pictures`, the app)", &banded),
        ("All in `finish`", &whole),
    ] {
        writeln!(
            report,
            "| {label} | {:.2} | {:.2} | {:.2} | {} | {} | {} |",
            run.steady_median,
            run.load_median,
            run.longest,
            run.long_frames,
            run.missed,
            run.frames
        )?;
    }
    for (label, run) in [("In bands", &banded), ("All in `finish`", &whole)] {
        writeln!(
            report,
            "\n{label}, set-up: {}. The new scene's first {AFTER_FRAMES} frames after the load: \
             longest {:.1} ms.",
            run.setup, run.after_longest
        )?;
        if !run.slow.is_empty() {
            writeln!(report, "\n{label}, frames over {SLOW_FRAME_MS} ms:\n")?;
            for line in &run.slow {
                writeln!(report, "- {line}")?;
            }
        }
    }
    let error = gl.error();
    if let Some(code) = error {
        gl.clear_errors();
        writeln!(report, "\nGL error 0x{code:x} after the run.")?;
    }
    Ok((report, error.is_none()))
}

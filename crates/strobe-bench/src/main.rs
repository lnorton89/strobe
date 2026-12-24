// ============================================================================
// Module:       strobe_bench (binary crate root)
// Description:  Renders every scene in a library on a headless or windowed
//               context, times each, and writes frames, a contact sheet and
//               a results table.
//
// Dependencies: clap, anyhow, image; strobe-gfx (contexts, player),
//               strobe-scene (loading, controls), strobe-diag (stderr log)
// ============================================================================

//! `strobe-bench`: the performance baseline.
//!
//! ```text
//! cargo run --release -p strobe-bench -- --library scenes --size 640x360
//! ```
//!
//! For each scene: load and compile it (timed), render a warm-up so
//! feedback and simulation scenes have history, then render `--frames`
//! frames with a `glFinish` after each, so every sample is the GPU's real
//! time for that frame rather than the time to queue it. Output goes to
//! `--out`: one PNG per scene, `contact-sheet.png`, and `results.md`.
//!
//! Frames are a pure function of time (fixed `dt`, synthetic audio), so
//! two runs on one machine render identical images — which is what makes
//! the PNGs usable as a visual regression check, and the timings
//! comparable across a change. The synthetic track drives the audio
//! textures too (`syn_Spectrum`, `syn_LevelTrail`), at the app's sizes, and
//! their upload is timed as part of the frame, as it is in the app (D496).
//!
//! `--scales 1,0.75,0.5` renders every scene again at each render scale and
//! adds a table of frame times per scale: the lever adaptive resolution
//! pulls on an old laptop (D64), measured.
//!
//! ## Which context
//!
//! `--context headless` opens an EGL *device* display: no window system,
//! which is what CI and a cloud container have. Windows' Intel driver
//! exposes no EGL devices, so there `--context window` opens one hidden
//! window through the same [`strobe_gfx::WindowedContext`] the app uses
//! (`--gl native|angle|auto` picks the backend) and runs the identical
//! loop from inside the event loop. The window only owns a context: scenes
//! render into the player's offscreen targets, nothing is ever swapped, and
//! the surface's vsync is off. `--context auto`, the default, tries
//! headless first and falls back to the window. The context code is
//! [`strobe_gfx::offscreen`], shared with `strobe-autocontrol` (D140).
//!
//! `--readback` runs the `textureFinalPass` readback checks on the same
//! context instead (latency, cost, busy GPU, resize, lost context; see
//! [`readback`]), so they can run on Windows, which has no headless EGL.
//!
//! `--floor` times what a frame costs before any scene work (the driver round
//! trip, the audio textures' upload, the picture's size and the per-frame
//! `glFinish`) with a one-colour scene, and writes `floor.md` (see
//! [`floor`]).
//!
//! `--picture-load` plays a scene while one that names a 4096-square picture
//! loads behind it and reports the frame gap (see [`picture`]).
//!
//! On a machine with no GPU (CI, a cloud container) the context is Mesa's
//! llvmpipe: absolute numbers are CPU rasterisation, but the *ranking* of
//! scenes and the effect of a renderer change hold.

mod cache;
mod deck;
mod floor;
mod picture;
mod post;
mod probe;
mod readback;
mod share;

use anyhow::{Context as _, Result, anyhow};
use clap::{Parser, ValueEnum};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;
use strobe_gfx::gl::Gl;
use strobe_gfx::offscreen::{self, ContextMode, Request};
use strobe_gfx::{
    Api, AudioTextures, Backend, Caps, FloatPrecision, FrameInputs, GlChoice, Mouse, Options,
    ScenePlayer,
};
use strobe_scene::SceneFolder;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::ControlBank;

/// The command line.
#[derive(Parser, Debug)]
#[command(
    name = "strobe-bench",
    about = "Render and time every scene in a library",
    group = clap::ArgGroup::new("mode").multiple(false)
)]
struct Cli {
    /// Folder of scene folders.
    #[arg(long, default_value = "scenes")]
    library: PathBuf,
    /// Render resolution, WIDTHxHEIGHT.
    #[arg(long, default_value = "640x360")]
    size: String,
    /// Timed frames per scene, at least one.
    #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u32).range(1..))]
    frames: u32,
    /// Untimed frames first, so feedback scenes have history.
    #[arg(long, default_value_t = 90)]
    warmup: u32,
    /// Render scales to time every scene at, comma-separated, as fractions
    /// of `--size` (`1,0.75,0.5`). The first gives the frames, the contact
    /// sheet and the main table; with more than one, `results.md` adds a
    /// table of each scene's mean frame time per scale.
    #[arg(long, default_value = "1")]
    scales: String,
    /// Seconds of scene time at the first frame.
    #[arg(long, default_value_t = 2.0)]
    start: f32,
    /// Where the GL context comes from: an EGL device with no window
    /// system (`headless`), one hidden window (`window`), or headless
    /// when a device exists and the window otherwise (`auto`).
    #[arg(long, value_enum, default_value_t = ContextArg::Auto)]
    context: ContextArg,
    /// GL backend for `--context window`: the platform's OpenGL 3.3
    /// core (`native`), ANGLE's OpenGL ES 3.0 (`angle`), or native then
    /// ANGLE (`auto`).
    #[arg(long, value_enum, default_value_t = GlArg::Auto)]
    gl: GlArg,
    /// Use a tiny undecorated window parked off-screen instead of a
    /// hidden one. Hidden is tried first anyway, and a tiny window is the
    /// fallback when a platform will not give a hidden one a GL surface.
    #[arg(long)]
    show_window: bool,
    /// Window contexts only: the stand-in window's client size,
    /// WIDTHxHEIGHT (default 16x16). The render never depends on it; use
    /// it to see whether a driver that draws black above some size limits
    /// work to the window (D296).
    #[arg(long)]
    window_size: Option<String>,
    /// Context dialect for headless (default desktop). In window mode the
    /// backend decides it, and this must agree: `gles` means ANGLE.
    #[arg(long, value_enum)]
    api: Option<ApiArg>,
    /// RGBA32F instead of the default RGBA16F for FLOAT passes.
    #[arg(long)]
    full: bool,
    /// One shared program per scene with a PASSINDEX uniform, instead of
    /// one specialised program per pass.
    #[arg(long)]
    shared: bool,
    /// Only scenes whose folder name contains this.
    #[arg(long)]
    filter: Option<String>,
    /// Meta control values to draw each saved frame through, as
    /// `name=value` pairs separated by commas, with a colour as three
    /// values joined by `:` (`hue=0.75,vert_mirror=1,low_color=1:0:0`), and
    /// `palette=Ember` for a built-in palette. The
    /// values are the stored ones, `0..1` (D578). Only the saved PNG goes
    /// through the meta stage; the timings stay the scene's own. For
    /// comparing a scene's look with Synesthesia's (S9).
    #[arg(long)]
    meta: Option<String>,
    /// With `--picture-load`: make each scene's picture decoder wait this many
    /// frames (at 60 Hz) before it starts, to see whether a stall moves with
    /// the decode (G-10).
    #[arg(long, value_name = "FRAMES", default_value_t = 0)]
    decode_delay: u32,
    /// With `--picture-load` and `--context window`: end each frame with the
    /// window's swap and no `glFinish`, as the app does, to see whether its
    /// real frame path shows a stall (G-10).
    #[arg(long)]
    present: bool,
    /// With `--picture-load`: draw a 1x1 scene after `begin` and one frame of
    /// the new scene after `finish`, timed apart, to see whether the driver's
    /// first-use work moves there (G-10).
    #[arg(long)]
    warm_up: bool,
    /// With `--picture-load`: run the picture decoder at below-normal thread
    /// priority (Windows), as the app can (G-10).
    #[arg(long)]
    decode_low_priority: bool,
    /// Override a scene control for the run, as `name=value` in the
    /// control's own units (a dropdown takes its option index, a colour three
    /// values joined by `:`). Repeatable: `--set steps=0 --set light_taps=0`
    /// times scene 10 at its cheapest. A scene without that control is
    /// left alone, with a warning. Timings and frames both use the value.
    #[arg(long = "set", value_name = "NAME=VALUE", value_parser = parse_set)]
    sets: Vec<(String, Vec<f32>)>,
    /// Save every timed frame, not just the last, as
    /// `sequence/<scene>/NNNNNN.png` under `--out`, for cutting a motion
    /// reel. Frames are 1/60 s apart from `--start` plus the warm-up, a
    /// pure function of time like the single frame, so a re-run gives the
    /// same pictures. Pair it with `--filter`, `--frames` and `--size`.
    #[arg(long)]
    sequence: bool,
    /// Output folder.
    #[arg(long, default_value = "target/bench")]
    out: PathBuf,
    /// Check the `textureFinalPass` readback on this context (latency,
    /// cost, busy GPU, resize, lost context) instead of benchmarking the
    /// library; writes `readback.md` (C-04).
    #[arg(long, group = "mode")]
    readback: bool,
    /// Time preparing a `--size` picture for Spout and NDI (the share
    /// stage's scaled draw, blackout, the UYVY pack and its asynchronous
    /// readback) against the first cut's synchronous readback, instead of
    /// benchmarking the library; writes `share.md` (M-06, D573).
    #[arg(long, group = "mode")]
    share: bool,
    /// Time the output post stage, the meta controls, at `--size`: skipped
    /// at neutral, invert alone, and every pixel control at once, instead
    /// of benchmarking the library; writes `post.md` (C-01).
    #[arg(long, group = "mode")]
    post: bool,
    /// Time the frame's fixed parts with the cheapest possible scene (the
    /// driver round trip, the audio upload, the picture's size, the
    /// per-frame `glFinish`) instead of benchmarking the library; writes
    /// `floor.md` (G-16).
    #[arg(long, group = "mode")]
    floor: bool,
    /// Time the playing scene's frames while a scene with a 4096-square
    /// picture loads behind it, in bands and whole, instead of benchmarking;
    /// writes `picture-load.md` (G-10).
    #[arg(long, group = "mode")]
    picture_load: bool,
    /// Load the library twice with the on-disk program cache, cold then
    /// warm, and report each total instead of benchmarking; the cache folder
    /// is `program-cache` under `--out`. Writes `cache.md` (G-14).
    #[arg(long, group = "mode")]
    cache: bool,
    /// Probe the driver at a ladder of sizes (plus `--size`) instead of
    /// benchmarking: does it clear, draw into and read back a target, and
    /// what viewport does it keep. Writes `probe.md`. For a machine whose
    /// frames come out black (D296).
    #[arg(long, group = "mode")]
    probe: bool,
    /// Time the staged deck at `--size`: this live scene (a folder name
    /// substring, as `--filter`) alone against it plus the `--stage` scene
    /// and the compositor's mix at `--mix`, instead of benchmarking the
    /// library; writes `deck.md` (U-32, U-33).
    #[arg(long, group = "mode", requires = "stage")]
    deck: Option<String>,
    /// The staged scene for `--deck`.
    #[arg(long, requires = "deck")]
    stage: Option<String>,
    /// The fader position for `--deck`, 0 to 1.
    #[arg(long, default_value_t = 0.5)]
    mix: f32,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ApiArg {
    Desktop,
    Gles,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum ContextArg {
    Auto,
    Headless,
    Window,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum GlArg {
    Auto,
    Native,
    Angle,
    /// ANGLE on Direct3D 11 only (ANGLE's default on Windows, named).
    AngleD3d11,
    /// ANGLE on Vulkan only: the GPU's Vulkan driver under GLES (D485).
    AngleVulkan,
    /// ANGLE on the desktop OpenGL driver only.
    AngleGl,
    /// ANGLE on Metal only (macOS).
    AngleMetal,
}

impl ApiArg {
    fn api(self) -> Api {
        match self {
            Self::Desktop => Api::DesktopCore33,
            Self::Gles => Api::Gles30,
        }
    }
}

impl ContextArg {
    fn mode(self) -> ContextMode {
        match self {
            Self::Auto => ContextMode::Auto,
            Self::Headless => ContextMode::Headless,
            Self::Window => ContextMode::Window,
        }
    }
}

impl GlArg {
    fn choice(self) -> GlChoice {
        match self {
            Self::Auto => GlChoice::Auto,
            Self::Native => GlChoice::Only(Backend::Native),
            Self::Angle
            | Self::AngleD3d11
            | Self::AngleVulkan
            | Self::AngleGl
            | Self::AngleMetal => GlChoice::Only(Backend::Angle),
        }
    }
}

/// One scene's results.
struct Row {
    name: String,
    /// The scene has a `script.js`, which the bench does not run (C-05).
    script: bool,
    compile_ms: f64,
    /// How long a frame would wait in a hand load: `begin` plus `finish`,
    /// without the background compile between (D555).
    blocked_ms: f64,
    mean_ms: f64,
    p95_ms: f64,
    max_ms: f64,
    image: Option<image::RgbaImage>,
    /// The scene's own frame, before any `--meta`, had a lit pixel.
    drew: bool,
    error: Option<String>,
}

fn main() -> Result<()> {
    // First, before anything can start a thread: `--gl angle-*` sets ANGLE's
    // backend through the environment (D485).
    let _ = strobe_gfx::gl::angle::choose_from_args(std::env::args_os());
    let cli = Cli::parse();
    // The renderer says things worth seeing in a benchmark run (a pass
    // double-buffered because it reads itself, D203; an asset that would
    // not load). To stderr only, filtered by `STROBE_LOG`; no session file.
    let _ = strobe_diag::logger::init_with(strobe_diag::logger::LoggerConfig {
        filter: strobe_diag::filter::Filter::from_env(),
        dir: None,
        stderr: true,
        max_file_bytes: strobe_diag::logger::MAX_FILE_BYTES,
    });
    let size = parse_size(&cli.size)?;
    let scales = parse_scales(&cli.scales)?;
    let window_size = cli
        .window_size
        .as_deref()
        .map(parse_size)
        .transpose()?
        .map(|[w, h]| [w.max(1) as u32, h.max(1) as u32]);
    let request = Request {
        mode: cli.context.mode(),
        api: cli.api.map(ApiArg::api),
        gl: cli.gl.choice(),
        tiny: cli.show_window,
        window_size,
    };
    if cli.present {
        if !cli.picture_load || cli.context.mode() != offscreen::ContextMode::Window {
            return Err(anyhow!(
                "--present needs --picture-load and --context window"
            ));
        }
        return offscreen::run_window_presenting(
            request.gl,
            request.tiny,
            request.window_size,
            |gl, caps, context, present| run(gl, caps, context, size, &scales, &cli, Some(present)),
        )?;
    }
    offscreen::run(
        &request,
        |why| println!("{why}"),
        |gl, caps, context| run(gl, caps, context, size, &scales, &cli, None),
    )?
}

/// The benchmark proper, on whichever context is current. `context`
/// says where the context came from, for the report.
fn run(
    gl: &Gl,
    caps: &Caps,
    context: &str,
    size: [i32; 2],
    scales: &[f32],
    cli: &Cli,
    present: Option<strobe_gfx::offscreen::Present<'_>>,
) -> Result<()> {
    let options = Options {
        specialise_passes: !cli.shared,
        float_precision: if cli.full {
            FloatPrecision::Full
        } else {
            FloatPrecision::Half
        },
    };
    println!(
        "{} | {} | {:?} | {context} | {}x{} | {} | float {:?} | parallel compile {}",
        caps.info.renderer,
        caps.info.version,
        caps.dialect,
        size[0],
        size[1],
        if options.specialise_passes {
            "per-pass programs"
        } else {
            "shared program"
        },
        options.float_precision,
        if caps.info.parallel_compile {
            "available"
        } else {
            "not available"
        },
    );

    // Context creation can leave an error flag set that is not the
    // scenes' doing.
    gl.clear_errors();
    std::fs::create_dir_all(&cli.out).with_context(|| format!("creating {}", cli.out.display()))?;
    if cli.probe {
        let (report, passed) = probe::run(gl, caps, context, size)?;
        println!("{report}");
        std::fs::write(cli.out.join("probe.md"), &report)?;
        let trace = gl.trace_summary();
        if !trace.is_empty() {
            println!("GL trace (STROBE_GL_TRACE):\n{trace}");
        }
        return if passed {
            Ok(())
        } else {
            Err(anyhow!(
                "the driver dropped work at some size; see probe.md"
            ))
        };
    }
    if let (Some(live), Some(staged)) = (cli.deck.as_deref(), cli.stage.as_deref()) {
        let params = deck::Params {
            library: &cli.library,
            live,
            staged,
            mix: cli.mix,
            size,
            options,
        };
        let (report, passed) = deck::run(gl, caps, context, &params)?;
        println!("{report}");
        std::fs::write(cli.out.join("deck.md"), &report)?;
        return if passed {
            Ok(())
        } else {
            Err(anyhow!("the deck run raised a GL error; see deck.md"))
        };
    }
    if cli.post {
        let (report, passed) = post::run(gl, caps, context, size)?;
        println!("{report}");
        std::fs::write(cli.out.join("post.md"), &report)?;
        return if passed {
            Ok(())
        } else {
            Err(anyhow!("the post stage raised a GL error; see post.md"))
        };
    }
    if cli.cache {
        let (report, passed) = cache::run(
            gl,
            caps,
            context,
            &cli.library,
            &cli.out.join("program-cache"),
            size,
            options,
        )?;
        println!("{report}");
        std::fs::write(cli.out.join("cache.md"), &report)?;
        return if passed {
            Ok(())
        } else {
            Err(anyhow!("the cache run left a GL error; see cache.md"))
        };
    }
    if cli.picture_load {
        strobe_gfx::set_picture_decode_delay(std::time::Duration::from_micros(
            u64::from(cli.decode_delay) * 16_667,
        ));
        if cli.decode_low_priority {
            strobe_gfx::set_picture_decode_hook(|| {
                // Nothing to do if Windows refuses: the decoder just runs at normal priority.
                let _ = strobe_diag::threads::lower_current_priority();
            });
        }
        let (report, passed) = picture::run(
            gl,
            caps,
            context,
            size,
            &cli.out,
            picture::Mode {
                present,
                warm: cli.warm_up,
            },
        )?;
        println!("{report}");
        std::fs::write(cli.out.join("picture-load.md"), &report)?;
        return if passed {
            Ok(())
        } else {
            Err(anyhow!(
                "the picture load raised a GL error; see picture-load.md"
            ))
        };
    }
    if cli.floor {
        let (report, passed) = floor::run(gl, caps, context, size)?;
        println!("{report}");
        std::fs::write(cli.out.join("floor.md"), &report)?;
        return if passed {
            Ok(())
        } else {
            Err(anyhow!("the floor run raised a GL error; see floor.md"))
        };
    }
    if cli.share {
        let (report, passed) = share::run(gl, caps, context, size)?;
        println!("{report}");
        std::fs::write(cli.out.join("share.md"), &report)?;
        return if passed {
            Ok(())
        } else {
            Err(anyhow!("the share check failed; see share.md"))
        };
    }
    if cli.readback {
        let (report, passed) = readback::run(gl, caps, context, size)?;
        println!("{report}");
        std::fs::write(cli.out.join("readback.md"), &report)?;
        return if passed {
            Ok(())
        } else {
            Err(anyhow!("the readback check failed; see readback.md"))
        };
    }
    let mut rows = Vec::new();
    let mut sweep: Vec<(String, Vec<Option<f64>>)> = Vec::new();
    let mut scale_failures: Vec<String> = Vec::new();
    for dir in strobe_scene::load::scan(&cli.library)? {
        let name = strobe_scene::load::folder_title(&dir);
        if cli
            .filter
            .as_ref()
            .is_some_and(|f| !name.contains(f.as_str()))
        {
            continue;
        }
        let row = bench_scene(gl, caps, &dir, &name, scaled(size, scales[0]), options, cli);
        if scales.len() > 1 {
            let mut means = vec![row.error.is_none().then_some(row.mean_ms)];
            for &scale in &scales[1..] {
                let at = bench_scene(gl, caps, &dir, &name, scaled(size, scale), options, cli);
                if let Some(error) = &at.error {
                    println!("{name:<28} FAILED at scale {scale}: {error}");
                    scale_failures.push(format!("{name} at scale {scale}"));
                }
                means.push(at.error.is_none().then_some(at.mean_ms));
            }
            sweep.push((name.clone(), means));
        }
        match &row.error {
            Some(error) => println!("{name:<28} FAILED: {error}"),
            None => println!(
                "{name:<28} compile {:>7.1} ms (blocks {:>7.1}) | frame mean {:>8.2} ms  p95 {:>8.2} ms  ({:>6.1} fps)",
                row.compile_ms,
                row.blocked_ms,
                row.mean_ms,
                row.p95_ms,
                1000.0 / row.mean_ms.max(0.001)
            ),
        }
        let mut row = row;
        if let Some(image) = &row.image {
            if is_black(image) {
                println!("{name:<28} warning: the frame is all black");
            }
            // A frame that cannot be saved fails its scene, not the run
            // before the report is written.
            let path = cli.out.join(format!("{name}.png"));
            if let Err(error) = image.save(&path) {
                println!("{name:<28} FAILED: saving {}: {error}", path.display());
                row.error = Some(format!("saving {}: {error}", path.display()));
            }
        }
        rows.push(row);
    }

    let trace = gl.trace_summary();
    if !trace.is_empty() {
        println!("\nGL trace (STROBE_GL_TRACE):\n{trace}");
    }
    write_contact_sheet(&rows, &cli.out.join("contact-sheet.png"))?;
    let mut report = report(&rows, caps, context, scaled(size, scales[0]), options, cli);
    if scales.len() > 1 {
        report.push_str(&sweep_table(&sweep, scales, size));
    }
    std::fs::write(cli.out.join("results.md"), &report)?;
    println!("\nwrote {}", cli.out.display());
    // Every frame and the report are written first, so a failing run still
    // leaves its evidence; then the exit status says it failed, which is
    // what lets CI's bench step catch a scene that no longer compiles (D56).
    verdict(&rows, &scale_failures)
}

/// The run's exit status from its rows and the failures at the sweep's
/// other scales.
fn verdict(rows: &[Row], scale_failures: &[String]) -> Result<()> {
    if rows.is_empty() {
        return Err(anyhow!(
            "no scene was benchmarked: `--library` holds no scene folder, or \
             `--filter` matched none"
        ));
    }
    let mut failed: Vec<&str> = rows
        .iter()
        .filter(|row| row.error.is_some())
        .map(|row| row.name.as_str())
        .collect();
    failed.extend(scale_failures.iter().map(String::as_str));
    // A context that draws nothing still times: on the projector mini-PC,
    // a hidden window in a Windows service's session 0 gave all-black
    // frames at a tenth of the real frame time, and the run looked fine.
    // Every frame black means no number in the report is real. The
    // scene's own frame decides, not the saved one: `--meta master=0`
    // darkens every PNG of a context that drew.
    let rendered: Vec<&Row> = rows.iter().filter(|row| row.error.is_none()).collect();
    if !rendered.is_empty() && rendered.iter().all(|row| !row.drew) {
        return Err(anyhow!(
            "every frame is all black, so the context drew nothing and the \
             timings are not real (a window in a session nobody sees, such as \
             a Windows service's? A driver that drops work above some size? \
             `--probe` finds the size, `STROBE_GL_TRACE=1` shows where the \
             renderer drew)"
        ));
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(anyhow!(
            "{} of {} scenes failed: {}",
            failed.len(),
            rows.len() + scale_failures.len(),
            failed.join(", ")
        ))
    }
}

/// Whether every pixel of `image` is black (alpha ignored).
fn is_black(image: &image::RgbaImage) -> bool {
    image
        .pixels()
        .all(|pixel| pixel.0[..3].iter().all(|&c| c == 0))
}

/// `--scales`: fractions of the size, each in `0.05..=1` (a scale above 1
/// is a bigger `--size`).
/// One `--set name=value`: the control's name and its value or values.
fn parse_set(text: &str) -> Result<(String, Vec<f32>), String> {
    let (name, value) = text
        .split_once('=')
        .ok_or_else(|| format!("--set: `{text}` is not name=value"))?;
    let name = name.trim();
    if name.is_empty() {
        return Err(format!("--set: `{text}` has no control name"));
    }
    let values = value
        .split(':')
        .map(|part| {
            part.trim()
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("--set: `{}` is not a number in `{text}`", part.trim()))
        })
        .collect::<Result<Vec<f32>, String>>()?;
    Ok((name.to_string(), values))
}

/// Writes each `--set` into `controls`, and returns the names this scene has
/// no control for.
fn apply_sets(controls: &mut ControlBank, sets: &[(String, Vec<f32>)]) -> Vec<String> {
    let mut missing = Vec::new();
    for (name, values) in sets {
        match controls.find(name) {
            Some(index) => controls.set(index, None, values),
            None => missing.push(name.clone()),
        }
    }
    missing
}

fn parse_scales(text: &str) -> Result<Vec<f32>> {
    // `split` yields at least one part, and an empty one fails to parse,
    // so the result is never empty.
    text.split(',')
        .map(|part| {
            let scale: f32 = part
                .trim()
                .parse()
                .map_err(|e| anyhow!("--scales: `{}` is not a scale: {e}", part.trim()))?;
            if (0.05..=1.0).contains(&scale) {
                Ok(scale)
            } else {
                Err(anyhow!("a scale must be between 0.05 and 1, got {scale}"))
            }
        })
        .collect()
}

/// `size` times `scale`, each edge at least one pixel.
fn scaled(size: [i32; 2], scale: f32) -> [i32; 2] {
    size.map(|edge| ((edge as f32 * scale).round() as i32).max(1))
}

/// The render-scale sweep as a Markdown table: each scene's mean frame
/// time at each scale, and what the last scale saves against the first.
fn sweep_table(sweep: &[(String, Vec<Option<f64>>)], scales: &[f32], size: [i32; 2]) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "\n## Render-scale sweep\n\nMean ms per frame at each render scale of {}x{}.\n",
        size[0], size[1]
    );
    let mut header = String::from("| Scene |");
    let mut rule = String::from("|---|");
    for &scale in scales {
        let [w, h] = scaled(size, scale);
        let _ = write!(header, " {scale} ({w}x{h}) |");
        rule.push_str("---:|");
    }
    let _ = writeln!(out, "{header} Saved |");
    let _ = writeln!(out, "{rule}---:|");
    for (name, means) in sweep {
        let mut line = format!("| {name} |");
        for mean in means {
            match mean {
                Some(ms) => {
                    let _ = write!(line, " {ms:.2} |");
                }
                None => line.push_str(" failed |"),
            }
        }
        let saved = match (
            means.first().copied().flatten(),
            means.last().copied().flatten(),
        ) {
            (Some(first), Some(last)) if first > 0.0 => {
                format!("{:.0}%", (1.0 - last / first) * 100.0)
            }
            _ => "n/a".to_string(),
        };
        let _ = writeln!(out, "{line} {saved} |");
    }
    out
}

/// `WIDTHxHEIGHT`, each edge `1..=16384`: GL's guaranteed texture size on
/// any machine this targets is far below that, and the gradient `--post`
/// and `--share` build is `w * h * 4` bytes before the driver is asked.
fn parse_size(text: &str) -> Result<[i32; 2]> {
    const LARGEST: i32 = 16384;
    let (w, h) = text
        .split_once(['x', 'X'])
        .ok_or_else(|| anyhow!("a size must be WIDTHxHEIGHT, got `{text}`"))?;
    let edge = |part: &str| -> Result<i32> {
        let value: i32 = part
            .trim()
            .parse()
            .map_err(|e| anyhow!("size `{text}`: `{}`: {e}", part.trim()))?;
        if (1..=LARGEST).contains(&value) {
            Ok(value)
        } else {
            Err(anyhow!("size `{text}`: each edge must be 1 to {LARGEST}"))
        }
    };
    Ok([edge(w)?, edge(h)?])
}

/// The player's finished frame drawn through the meta stage with the
/// values `spec` names (see `--meta`), top row first.
fn meta_frame(gl: &Gl, caps: &Caps, player: &ScenePlayer, spec: &str) -> Result<Vec<u8>> {
    let mut bank = strobe_scene::meta::bank()?;
    let mut palette = None;
    for pair in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (name, value) = pair
            .split_once('=')
            .ok_or_else(|| anyhow!("`{pair}` is not name=value"))?;
        if name.trim() == "palette" {
            palette = strobe_scene::palette::Library::default()
                .find(value)
                .and_then(|found| strobe_scene::palette::Ramp::new(found.colours()));
            if palette.is_none() {
                return Err(anyhow!("no built-in palette `{value}`"));
            }
            continue;
        }
        let values = value
            .split(':')
            .map(|v| v.trim().parse::<f32>())
            .collect::<Result<Vec<f32>, _>>()
            .map_err(|e| anyhow!("`{pair}`: {e}"))?;
        let index = bank
            .find(name.trim())
            .ok_or_else(|| anyhow!("no meta control `{name}`"))?;
        bank.set(index, None, &values);
    }
    bank.tick(1.0);
    let values = strobe_scene::meta::MetaValues::read(&bank).with_palette(palette);
    let mut post = strobe_gfx::Post::new(gl, caps, player.render_size())
        .map_err(|e| anyhow!("post stage: {e}"))?;
    post.render(player.output_texture(), &values)
        .map_err(|e| anyhow!("post stage: {e}"))?;
    Ok(post.read_output())
}

fn bench_scene(
    gl: &Gl,
    caps: &Caps,
    dir: &Path,
    name: &str,
    size: [i32; 2],
    options: Options,
    cli: &Cli,
) -> Row {
    // Start clean: an earlier scene that failed part-way (a refused
    // allocation before an incomplete framebuffer) returns before its own
    // check and leaves its error flag for this one to read.
    gl.clear_errors();
    let script = dir.join("script.js").is_file();
    let failed = |error: String| Row {
        name: name.to_string(),
        script,
        compile_ms: 0.0,
        blocked_ms: 0.0,
        mean_ms: 0.0,
        p95_ms: 0.0,
        max_ms: 0.0,
        image: None,
        drew: false,
        error: Some(error),
    };
    let scene = match SceneFolder::load(dir) {
        Ok(scene) => scene,
        Err(error) => return failed(error.to_string()),
    };
    let mut controls = match ControlBank::new(scene.def.controls.clone()) {
        Ok(controls) => controls,
        Err(error) => return failed(error.to_string()),
    };
    for name in apply_sets(&mut controls, &cli.sets) {
        eprintln!("warning: {}: no control `{name}` to --set", scene.def.title);
    }
    let transitions: Vec<f32> = scene
        .def
        .transition_uniforms
        .iter()
        .map(|t| t.initial)
        .collect();

    // Timed as the app loads a scene by hand (D555): `begin` hands the
    // shaders to the driver, the driver is polled until it is done, and
    // `finish` resolves and allocates. `compile` is the whole wall time;
    // `blocked` is the part a frame would wait for, `begin` plus `finish`.
    // On a driver without background compiles they are the same.
    let compile_start = Instant::now();
    let pending = match ScenePlayer::begin(gl, caps, &scene, size, options, &[]) {
        Ok(pending) => pending,
        Err(error) => return failed(error.to_string()),
    };
    let mut blocked = compile_start.elapsed();
    while !pending.ready(gl) {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let finish_start = Instant::now();
    let mut player = match pending.finish(gl, caps) {
        Ok(player) => player,
        Err(error) => return failed(error.to_string()),
    };
    gl.finish();
    blocked += finish_start.elapsed();
    let compile_ms = compile_start.elapsed().as_secs_f64() * 1000.0;
    let blocked_ms = blocked.as_secs_f64() * 1000.0;

    // The app's audio texture sizes (strobe-audio's default layout, D269),
    // filled from the synthetic track as the app fills them without a
    // device, so a scene that draws the spectrum is timed drawing one.
    const SPECTRUM_TEXELS: usize = 1024;
    const TRAIL_TEXELS: usize = 256;
    const TRAIL_SECONDS: f32 = 4.0;
    let mut audio = vec![0.0; SCALARS.len()];
    let mut spectrum = vec![[0.0_f32; 4]; SPECTRUM_TEXELS];
    let mut level_trail = vec![[0.0_f32; 4]; TRAIL_TEXELS];
    let dt = 1.0 / 60.0;
    let mut times = Vec::with_capacity(cli.frames as usize);
    for frame in 0..frame_count(cli.warmup, cli.frames) {
        let time = cli.start + frame as f32 * dt;
        strobe_scene::synthetic::fill(time, &mut audio);
        strobe_scene::synthetic::fill_textures(
            time,
            &mut spectrum,
            &mut level_trail,
            TRAIL_SECONDS,
        );
        controls.tick(dt);
        let start = Instant::now();
        player.upload_audio(&AudioTextures {
            spectrum: &spectrum,
            level_trail: &level_trail,
            shadertoy: None,
        });
        player.render(&FrameInputs {
            time,
            frame,
            mouse: Mouse::default(),
            audio: &audio,
            controls: &controls,
            transitions: &transitions,
        });
        gl.finish();
        if frame >= u64::from(cli.warmup) {
            times.push(start.elapsed().as_secs_f64() * 1000.0);
            if cli.sequence {
                // Outside the timed span: the readback is not the scene's.
                let number = frame - u64::from(cli.warmup);
                if let Err(error) = save_sequence_frame(&player, cli, name, number) {
                    return failed(format!("--sequence: {error}"));
                }
            }
        }
    }
    if let Some(code) = gl.error() {
        // The first is reported; the rest are cleared so they are not the
        // next scene's.
        gl.clear_errors();
        return failed(format!("GL error 0x{code:x}"));
    }

    // A scene that pins its final pass (D280) renders at its own size.
    let [width, height] = player.render_size();
    let own = player.read_output();
    let drew = own.as_chunks::<4>().0.iter().any(|px| px[..3] != [0, 0, 0]);
    let pixels = match &cli.meta {
        None => own,
        Some(spec) => match meta_frame(gl, caps, &player, spec) {
            Ok(pixels) => pixels,
            Err(error) => return failed(format!("--meta: {error}")),
        },
    };
    let Some(image) = image::RgbaImage::from_raw(width as u32, height as u32, pixels) else {
        return failed(format!("the frame read back is not {width}x{height}"));
    };
    times.sort_by(f64::total_cmp);
    let mean_ms = times.iter().sum::<f64>() / times.len().max(1) as f64;
    let p95_ms = p95(&times);
    Row {
        name: name.to_string(),
        script,
        compile_ms,
        blocked_ms,
        mean_ms,
        p95_ms,
        max_ms: times.last().copied().unwrap_or(0.0),
        drew,
        image: Some(image),
        error: None,
    }
}

/// Writes the player's current output as frame `number` of `name`'s
/// `--sequence` folder under `--out`.
fn save_sequence_frame(player: &ScenePlayer, cli: &Cli, name: &str, number: u64) -> Result<()> {
    let [width, height] = player.render_size();
    let pixels = player.read_output();
    let image = image::RgbaImage::from_raw(width as u32, height as u32, pixels)
        .ok_or_else(|| anyhow!("the frame read back is not {width}x{height}"))?;
    let folder = cli.out.join("sequence").join(name);
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(format!("{number:06}.png"));
    image
        .save(&path)
        .with_context(|| format!("saving {}", path.display()))
}

/// The 95th percentile of `sorted` (ascending), or 0 when it is empty.
fn p95(sorted: &[f64]) -> f64 {
    // Nearest rank: the smallest sample with 95% of them at or below it.
    // `floor(n * 0.95)` as an index is one rank too high, and the maximum
    // whenever there are fewer than 20 samples, as in CI's 10-frame run.
    let rank = ((sorted.len() as f64) * 0.95).ceil() as usize;
    sorted.get(rank.saturating_sub(1)).copied().unwrap_or(0.0)
}

/// How many frames a scene renders: the warm-up and the timed ones.
fn frame_count(warmup: u32, frames: u32) -> u64 {
    u64::from(warmup) + u64::from(frames)
}

/// Thumbnails of every rendered scene in a grid, five across.
fn write_contact_sheet(rows: &[Row], path: &Path) -> Result<()> {
    const THUMB: [u32; 2] = [320, 180];
    const COLUMNS: u32 = 5;
    let images: Vec<&image::RgbaImage> = rows.iter().filter_map(|row| row.image.as_ref()).collect();
    if images.is_empty() {
        return Ok(());
    }
    let count = images.len() as u32;
    let rows_needed = count.div_ceil(COLUMNS);
    let mut sheet = image::RgbaImage::from_pixel(
        THUMB[0] * COLUMNS.min(count),
        THUMB[1] * rows_needed,
        image::Rgba([0, 0, 0, 255]),
    );
    for (i, img) in images.into_iter().enumerate() {
        let thumb = image::imageops::resize(
            img,
            THUMB[0],
            THUMB[1],
            image::imageops::FilterType::Triangle,
        );
        let (x, y) = (
            (i as u32 % COLUMNS) * THUMB[0],
            (i as u32 / COLUMNS) * THUMB[1],
        );
        image::imageops::overlay(&mut sheet, &thumb, i64::from(x), i64::from(y));
    }
    sheet.save(path)?;
    Ok(())
}

/// The results as a Markdown table.
fn report(
    rows: &[Row],
    caps: &Caps,
    context: &str,
    size: [i32; 2],
    options: Options,
    cli: &Cli,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# Strobe benchmark\n");
    let _ = writeln!(
        out,
        "- Renderer: {} ({})\n- Parallel shader compile: {}\n- Context: {}\n- Dialect: {:?}\n- Resolution: {}x{}\n- Programs: {}\n- Float passes: {:?}\n- Frames: {} timed after {} warm-up\n- Audio: the synthetic 120 BPM track, its levels and its textures (`syn_Spectrum` 1024 texels, `syn_LevelTrail` 256), uploaded inside each timed frame\n",
        caps.info.renderer,
        caps.info.version,
        if caps.info.parallel_compile {
            "available"
        } else {
            "not available"
        },
        context,
        caps.dialect,
        size[0],
        size[1],
        if options.specialise_passes {
            "one per pass (PASSINDEX constant)"
        } else {
            "shared (PASSINDEX uniform)"
        },
        options.float_precision,
        cli.frames,
        cli.warmup,
    );
    let scripted = rows.iter().filter(|row| row.script).count();
    if scripted > 0 {
        let _ = writeln!(
            out,
            "**Scripts are not run.** The {scripted} scene(s) marked * have a `script.js`; \
             here they render with their uniforms' defaults, so their times are not what \
             they cost in the app. `cargo xtask corpus` runs scripts and reports their \
             frame time.\n"
        );
    }
    let _ = writeln!(
        out,
        "| Scene | Compile ms | Blocks ms | Mean ms | p95 ms | Max ms | FPS |"
    );
    let _ = writeln!(out, "|---|---:|---:|---:|---:|---:|---:|");
    for row in rows {
        match &row.error {
            Some(error) => {
                let _ = writeln!(
                    out,
                    "| {}{} | failed: {} | | | | | |",
                    row.name,
                    if row.script { " *" } else { "" },
                    error.replace('\n', " ")
                );
            }
            None => {
                let _ = writeln!(
                    out,
                    "| {}{} | {:.1} | {:.1} | {:.2} | {:.2} | {:.2} | {:.1} |",
                    row.name,
                    if row.script { " *" } else { "" },
                    row.compile_ms,
                    row.blocked_ms,
                    row.mean_ms,
                    row.p95_ms,
                    row.max_ms,
                    1000.0 / row.mean_ms.max(0.001)
                );
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_frame_with_no_colour_at_all_is_black() -> Result<()> {
        let black = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 255]));
        assert!(is_black(&black), "all zero is black");
        let mut one = black.clone();
        one.put_pixel(3, 3, image::Rgba([0, 0, 1, 255]));
        assert!(!is_black(&one), "one lit pixel is not black");
        Ok(())
    }

    fn row(name: &str, error: Option<&str>, image: [u8; 3], drew: bool) -> Row {
        Row {
            name: name.to_string(),
            script: false,
            compile_ms: 1.0,
            blocked_ms: 1.0,
            mean_ms: 1.0,
            p95_ms: 1.0,
            max_ms: 1.0,
            image: error.is_none().then(|| {
                image::RgbaImage::from_pixel(2, 2, image::Rgba([image[0], image[1], image[2], 255]))
            }),
            drew,
            error: error.map(str::to_string),
        }
    }

    /// A headless context, or `None` (after saying so) when none exists here.
    pub(crate) fn headless() -> Result<Option<strobe_gfx::Headless>> {
        match strobe_gfx::Headless::new(Api::DesktopCore33) {
            Ok(headless) => Ok(Some(headless)),
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no headless context ({error})"));
                Ok(None)
            }
            Err(error) => Err(anyhow!("headless context required: {error}")),
        }
    }

    #[test]
    fn an_error_an_earlier_scene_left_does_not_fail_the_next() -> Result<()> {
        let Some(headless) = headless()? else {
            return Ok(());
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let library = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenes");
        let Some(dir) = strobe_scene::load::scan(&library)?.into_iter().next() else {
            return Err(anyhow!("no scene in {}", library.display()));
        };
        let cli = Cli::try_parse_from(["strobe-bench", "--frames", "1", "--warmup", "0"])?;
        // GL_INVALID_VALUE, as a scene that failed in `finish` after a
        // refused allocation leaves behind.
        gl.viewport(-1, -1);
        let row = bench_scene(gl, &caps, &dir, "next", [32, 18], Options::default(), &cli);
        assert!(row.error.is_none(), "a good scene passes: {:?}", row.error);
        Ok(())
    }

    #[test]
    fn p95_is_the_nearest_rank_not_the_maximum() -> Result<()> {
        let twenty: Vec<f64> = (1..=20).map(f64::from).collect();
        assert!(
            (p95(&twenty) - 19.0).abs() < 1e-9,
            "p95 of 1..=20 is 19, got {}",
            p95(&twenty)
        );
        let hundred: Vec<f64> = (1..=100).map(f64::from).collect();
        assert!(
            (p95(&hundred) - 95.0).abs() < 1e-9,
            "p95 of 1..=100 is 95, got {}",
            p95(&hundred)
        );
        assert!(
            (p95(&[7.0]) - 7.0).abs() < 1e-9,
            "one sample is its own p95"
        );
        assert!(p95(&[]).abs() < 1e-9, "no samples is zero");
        Ok(())
    }

    #[test]
    fn the_frame_count_does_not_overflow() -> Result<()> {
        assert_eq!(
            frame_count(u32::MAX, 2),
            u64::from(u32::MAX) + 2,
            "warm-up plus frames is summed in u64"
        );
        Ok(())
    }

    #[test]
    fn a_failure_at_another_scale_fails_the_run() -> Result<()> {
        let rows = [row("a", None, [9, 9, 9], true)];
        assert!(verdict(&rows, &[]).is_ok(), "a clean run passes");
        let failures = ["a at 0.5: GL error 0x505".to_string()];
        let Err(error) = verdict(&rows, &failures) else {
            return Err(anyhow!(
                "a scene that fails at a sweep scale must fail the run"
            ));
        };
        assert!(
            error.to_string().contains("a at 0.5"),
            "names the scale: {error}"
        );
        Ok(())
    }

    #[test]
    fn a_run_that_benchmarks_no_scene_fails() -> Result<()> {
        assert!(
            verdict(&[], &[]).is_err(),
            "no scene matched, so nothing was measured"
        );
        Ok(())
    }

    #[test]
    fn meta_that_darkens_the_saved_frame_is_not_a_dead_context() -> Result<()> {
        // `--meta master=0`: the PNG is black, the scene drew.
        let rows = [row("a", None, [0, 0, 0], true)];
        assert!(verdict(&rows, &[]).is_ok(), "the scene's own frame was lit");
        let dead = [row("a", None, [0, 0, 0], false)];
        assert!(
            verdict(&dead, &[]).is_err(),
            "a scene frame that is black still fails"
        );
        Ok(())
    }

    #[test]
    fn set_overrides_a_control_and_names_the_ones_a_scene_lacks() -> Result<()> {
        use strobe_scene::scene::SceneDef;
        let def = SceneDef::parse(
            r#"{ "CONTROLS": [
                { "NAME": "steps", "TYPE": "dropdown", "LABELS": ["low", "high"], "VALUES": [32, 80], "DEFAULT": 1 },
                { "NAME": "speed", "TYPE": "slider", "MIN": 0.0, "MAX": 3.0, "DEFAULT": 1.0 }
            ] }"#,
            "set",
        )?;
        let mut controls = ControlBank::new(def.controls.clone())?;
        let sets = [
            parse_set("steps=0").map_err(|e| anyhow!(e))?,
            parse_set("speed=9").map_err(|e| anyhow!(e))?,
            parse_set("nope=1").map_err(|e| anyhow!(e))?,
        ];
        let missing = apply_sets(&mut controls, &sets);
        assert_eq!(missing, ["nope"], "only the unknown control is reported");
        let target = |name: &str| {
            controls
                .find(name)
                .and_then(|i| controls.target(i))
                .and_then(|v| v.first().copied())
        };
        assert_eq!(target("steps"), Some(0.0), "the dropdown took its index");
        assert_eq!(target("speed"), Some(3.0), "a slider clamps to its range");
        assert!(parse_set("steps").is_err(), "no value");
        assert!(parse_set("=1").is_err(), "no name");
        assert!(parse_set("a=x").is_err(), "not a number");
        assert_eq!(
            parse_set("c=1:0:0.5").map_err(|e| anyhow!(e))?.1.len(),
            3,
            "a colour"
        );
        Ok(())
    }

    #[test]
    fn a_size_must_be_two_positive_edges() -> Result<()> {
        assert_eq!(parse_size("640x360")?, [640, 360], "plain");
        assert_eq!(parse_size(" 64 X 36 ")?, [64, 36], "spaces and capital X");
        for bad in ["0x0", "640x-360", "1280x", "x720", "100000x100000", "640"] {
            let Err(error) = parse_size(bad) else {
                return Err(anyhow!("{bad} must be refused"));
            };
            assert!(
                error.to_string().contains(bad),
                "the error names `{bad}`: {error}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_bad_scale_says_which_part() -> Result<()> {
        assert_eq!(parse_scales("1, 0.5")?, vec![1.0, 0.5], "two scales");
        for bad in ["1,,0.5", "0", "1.5", "NaN", "-1", "half"] {
            let Err(error) = parse_scales(bad) else {
                return Err(anyhow!("{bad} must be refused"));
            };
            assert!(error.to_string().contains("scale"), "`{bad}`: {error}");
        }
        Ok(())
    }

    #[test]
    fn zero_frames_and_two_modes_are_refused() -> Result<()> {
        assert!(
            Cli::try_parse_from(["strobe-bench", "--frames", "0"]).is_err(),
            "zero timed frames would report made-up numbers"
        );
        assert!(
            Cli::try_parse_from(["strobe-bench", "--probe", "--readback"]).is_err(),
            "two modes at once would run only the first"
        );
        assert!(
            Cli::try_parse_from(["strobe-bench", "--readback"]).is_ok(),
            "one mode is fine"
        );
        assert!(
            Cli::try_parse_from(["strobe-bench", "--sequence", "--filter", "18-"]).is_ok(),
            "--sequence is a plain flag beside the library run"
        );
        assert!(
            Cli::try_parse_from(["strobe-bench", "--floor"]).is_ok(),
            "the floor is a mode"
        );
        assert!(
            Cli::try_parse_from(["strobe-bench", "--floor", "--post"]).is_err(),
            "the floor and another mode"
        );
        assert!(
            Cli::try_parse_from(["strobe-bench", "--picture-load"]).is_ok(),
            "the picture load is a mode"
        );
        Ok(())
    }
}

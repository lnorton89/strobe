// ============================================================================
// Module:       strobe_bench::post
// Description:  `--post`: what the output post stage (the meta controls)
//               costs a frame on the context the bench opened.
//
// Dependencies: anyhow; strobe-gfx (post stage, Gl), strobe-scene (meta
//               values)
// ============================================================================

//! The meta controls' post stage timed on a real driver (backlog C-01).
//!
//! Each row runs the stage on a still `--size` gradient [`FRAMES`] times
//! with one `glFinish` at the end, so the number is the pass's GPU cost per
//! frame with no per-frame stall in it. Every row runs twice and the faster
//! run is kept, so the first row does not carry the driver's warm-up:
//!
//! 1. Neutral: `Post::apply` skips the pass entirely, the cost at rest.
//! 2. Invert alone: the cheapest pass that draws.
//! 3. A palette alone: Strobe's five-colour ramp (D1271).
//! 4. Every pixel control off neutral at once: both mirrors, Limit Colors,
//!    invert, hue, saturation, contrast, gamma, brightness and master.
//! 5. The same with a palette as well: the heaviest the stage gets.

use anyhow::{Result, anyhow};
use std::fmt::Write as _;
use std::time::Instant;
use strobe_gfx::gl::{Format, Gl, Sampling};
use strobe_gfx::{Caps, Post};
use strobe_scene::meta::MetaValues;

/// Timed frames per row.
const FRAMES: u32 = 1000;

/// Untimed frames before each row.
const WARMUP: u32 = 100;

/// Every pixel control away from neutral.
fn everything() -> MetaValues {
    MetaValues {
        master: 0.9,
        invert: true,
        brightness: 1.2,
        gamma: 1.3,
        contrast: 1.2,
        hue: 0.1,
        saturation: 1.5,
        vert_mirror: true,
        hor_mirror: true,
        limit_colors: true,
        ..MetaValues::default()
    }
}

/// Runs the rows and returns the report, and whether no GL error was
/// raised (the timings of a pass the driver refused are not its cost).
pub(crate) fn run(gl: &Gl, caps: &Caps, context: &str, size: [i32; 2]) -> Result<(String, bool)> {
    gl.clear_errors();
    let [width, height] = size;
    let pixels: Vec<u8> = (0..height)
        .flat_map(|y| {
            (0..width).flat_map(move |x| {
                [
                    (x * 255 / width.max(1)) as u8,
                    (y * 255 / height.max(1)) as u8,
                    128,
                    255,
                ]
            })
        })
        .collect();
    let source = gl
        .texture_2d(
            width,
            height,
            Format::Rgba8,
            Sampling::LINEAR_CLAMP,
            Some(&pixels),
        )
        .map_err(|e| anyhow!("source texture: {e}"))?;
    let mut post = Post::new(gl, caps, size).map_err(|e| anyhow!("post stage: {e}"))?;

    let ramp = strobe_scene::palette::Library::default()
        .all()
        .first()
        .and_then(|palette| strobe_scene::palette::Ramp::new(palette.colours()));
    let rows = [
        ("Neutral (the pass is skipped)", MetaValues::default()),
        (
            "Invert alone",
            MetaValues {
                invert: true,
                ..MetaValues::default()
            },
        ),
        ("A palette alone", MetaValues::default().with_palette(ramp)),
        ("Every pixel control off neutral", everything()),
        (
            "Every pixel control and a palette",
            everything().with_palette(ramp),
        ),
    ];
    let mut report = String::new();
    writeln!(report, "# Post stage (meta controls) at {width}x{height}\n")?;
    writeln!(report, "Context: {context}\n")?;
    writeln!(
        report,
        "{FRAMES} frames a row, one `glFinish` at the end, the faster of two runs; ms per frame.\n"
    )?;
    writeln!(report, "| Row | ms per frame |")?;
    writeln!(report, "|---|---:|")?;
    for (label, values) in rows {
        let mut best = f64::INFINITY;
        for _ in 0..2 {
            for _ in 0..WARMUP {
                post.apply(&source, &values)
                    .map_err(|e| anyhow!("{label}: {e}"))?;
            }
            gl.finish();
            let start = Instant::now();
            for _ in 0..FRAMES {
                post.apply(&source, &values)
                    .map_err(|e| anyhow!("{label}: {e}"))?;
            }
            gl.finish();
            best = best.min(start.elapsed().as_secs_f64() * 1000.0 / f64::from(FRAMES));
        }
        writeln!(report, "| {label} | {best:.3} |")?;
    }
    let error = gl.error();
    if let Some(code) = error {
        gl.clear_errors();
        writeln!(report, "\nGL error 0x{code:x} after the run.")?;
    }
    Ok((report, error.is_none()))
}

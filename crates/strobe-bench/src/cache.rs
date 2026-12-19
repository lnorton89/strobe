// ============================================================================
// Module:       strobe_bench::cache
// Description:  `--cache`: what loading the library costs with the program
//               cache cold and warm, scene by scene.
//
// Dependencies: anyhow; strobe-gfx (player, Gl, program cache),
//               strobe-scene (library scan)
// ============================================================================

//! The program cache timed on a real driver (backlog G-14, D938).
//!
//! The library is loaded twice with the on-disk cache on, each scene built
//! as the app builds one (`begin`, poll until the driver is done, `finish`)
//! and dropped again:
//!
//! 1. **Cold**: the cache folder is emptied first, so every program
//!    compiles from source and is then stored.
//! 2. **Warm**: the same loads against the files the cold run wrote, so
//!    every program that the driver accepts is linked from its binary.
//!
//! The report gives each pass's total and the warm total as a share of the
//! cold one; the target is under 15%. A driver that keeps no program
//! binaries says so and times nothing.

use anyhow::{Result, anyhow};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;
use strobe_gfx::gl::Gl;
use strobe_gfx::{Caps, Options, ScenePlayer};
use strobe_scene::SceneFolder;

/// The warm total as a share of the cold one that counts as a pass.
const TARGET_SHARE: f64 = 0.15;

/// One load pass over the library: per scene milliseconds, and how many
/// scenes failed to load.
fn load_all(
    gl: &Gl,
    caps: &Caps,
    dirs: &[PathBuf],
    size: [i32; 2],
    options: Options,
) -> (Vec<(String, f64)>, usize) {
    let mut rows = Vec::new();
    let mut failed = 0;
    for dir in dirs {
        let name = strobe_scene::load::folder_title(dir);
        let Ok(scene) = SceneFolder::load(dir) else {
            failed += 1;
            continue;
        };
        let began = Instant::now();
        let built = ScenePlayer::begin(gl, caps, &scene, size, options, &[]).and_then(|pending| {
            while !pending.ready(gl) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            pending.finish(gl, caps)
        });
        gl.finish();
        let ms = began.elapsed().as_secs_f64() * 1000.0;
        match built {
            Ok(player) => {
                drop(player);
                rows.push((name, ms));
            }
            Err(_) => failed += 1,
        }
    }
    (rows, failed)
}

/// Runs the cold and warm loads in `cache_dir`. Returns the report and
/// whether the run was clean (no GL error left behind).
pub(crate) fn run(
    gl: &Gl,
    caps: &Caps,
    context: &str,
    library: &Path,
    cache_dir: &Path,
    size: [i32; 2],
    options: Options,
) -> Result<(String, bool)> {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# Program cache\n\n- Renderer: {} ({})\n- Context: {context}\n- Dialect: {:?}\n- Cache folder: `{}`\n",
        caps.info.renderer,
        caps.info.version,
        caps.dialect,
        cache_dir.display()
    );
    if !gl.enable_program_cache(cache_dir.to_path_buf(), &format!("{:?}", caps.dialect)) {
        let _ = writeln!(
            out,
            "This driver keeps no program binaries, so nothing was cached or timed."
        );
        return Ok((out, true));
    }
    let dirs = strobe_scene::load::scan(library)?;
    gl.clear_errors();

    gl.clear_program_cache();
    let (cold, cold_failed) = load_all(gl, caps, &dirs, size, options);
    let (_, _, stored) = gl.program_cache_counts();
    let before = gl.program_cache_counts();
    let (warm, warm_failed) = load_all(gl, caps, &dirs, size, options);
    let after = gl.program_cache_counts();

    let cold_total: f64 = cold.iter().map(|(_, ms)| ms).sum();
    let warm_total: f64 = warm.iter().map(|(_, ms)| ms).sum();
    let share = if cold_total > 0.0 {
        warm_total / cold_total
    } else {
        0.0
    };
    let _ = writeln!(out, "| Scene | Cold ms | Warm ms |\n|---|---:|---:|");
    for (name, cold_ms) in &cold {
        let warm_ms = warm
            .iter()
            .find(|(warm_name, _)| warm_name == name)
            .map_or(f64::NAN, |(_, ms)| *ms);
        let _ = writeln!(out, "| {name} | {cold_ms:.1} | {warm_ms:.1} |");
    }
    let _ = writeln!(
        out,
        "\n- Scenes: {} loaded cold, {} warm ({} and {} failed)\n- Programs stored by the cold run: {stored}\n- Warm run: {} hits, {} misses\n- **Cold total: {cold_total:.0} ms. Warm total: {warm_total:.0} ms ({:.1}% of cold; target under {:.0}%).**",
        cold.len(),
        warm.len(),
        cold_failed,
        warm_failed,
        after.0 - before.0,
        after.1 - before.1,
        share * 100.0,
        TARGET_SHARE * 100.0
    );
    let clean = gl.error().is_none();
    if !clean {
        let _ = writeln!(out, "\nA GL error was left behind.");
    }
    gl.disable_program_cache();
    if share > TARGET_SHARE {
        let _ = writeln!(out, "\nThe warm run is over the target.");
    }
    if cold.is_empty() {
        return Err(anyhow!("no scene in {} loaded", library.display()));
    }
    Ok((out, clean))
}

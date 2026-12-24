// ============================================================================
// Module:       sandbox (integration test)
// Description:  Drives the browser sandbox's engine on the headless GLES 3.0
//               context, the dialect WebGL2 speaks.
//
// Dependencies: anyhow, serde_json; strobe-web (sandbox), strobe-gfx
//               (headless context, the app's player), strobe-scene (scene
//               folders, presets), strobe-autocontrol (the app's generate),
//               strobe-audio (the analyser); the corpus gate's fixture scenes
// ============================================================================

//! The sandbox's behaviour the /play page depends on, without a browser.
//!
//! WebGL2 is GLSL ES 3.00, so the headless GLES 3.0 context compiles what
//! the browser compiles. Where no headless EGL exists the tests report a
//! skip and pass, unless `STROBE_REQUIRE_HEADLESS_GL` is set (CI's Linux
//! job), as the renderer tests do.
//!
//! The parity tests (D554) play the corpus gate's `media-image` and
//! `include-file` fixtures both ways, the app's (the folder from disk,
//! `ScenePlayer`) and the sandbox's (the files and pictures as the page
//! holds them), and require the same bytes.
//!
//! Generate controls (D558) is compared with the app's [`generate`] the same
//! way: the same scene must get the same controls and the same files.

#![cfg(not(target_arch = "wasm32"))]

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use strobe_autocontrol::{Options as GenerateOptions, generate, rewritten_files};
use strobe_gfx::{Api, Caps, Headless};
use strobe_scene::SceneFolder;
use strobe_web::sandbox::{
    AudioSource, FrameRequest, Sandbox, canvas_mouse, extra_type, fit_size, parse_extras,
};

fn headless() -> Result<Option<Headless>> {
    match Headless::new(Api::Gles30) {
        Ok(headless) => Ok(Some(headless)),
        Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
            strobe_gfx::skip::note(format_args!("no headless GLES context ({error})"));
            Ok(None)
        }
        Err(error) => Err(anyhow!("headless GLES context required: {error}")),
    }
}

const SIZE: [i32; 2] = [32, 18];

const SOLID: &str =
    r#"{"CONTROLS":[{"NAME":"level","TYPE":"slider","MIN":0,"MAX":1,"DEFAULT":0.5,"PARAMS":1}]}"#;

fn files<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |name| {
        pairs
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, text)| (*text).to_string())
    }
}

/// A page that holds no pictures.
fn no_assets(_: &str) -> Option<Vec<u8>> {
    None
}

fn centre_red(sandbox: &Sandbox) -> Option<u8> {
    let [w, h] = sandbox.render_size();
    let pixels = sandbox.read_output();
    let index = (((h / 2) * w + w / 2) * 4) as usize;
    pixels.get(index).copied()
}

fn draw(sandbox: &mut Sandbox, frame: u64) {
    sandbox.frame(&FrameRequest {
        time: frame as f32 / 60.0,
        dt: 1.0 / 60.0,
        frame,
        ..FrameRequest::default()
    });
}

#[test]
fn silence_allocates_nothing_per_frame() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    sandbox.set_audio_source(AudioSource::Silent);
    draw(&mut sandbox, 0);
    let before = sandbox.audio_scalars().as_ptr();
    draw(&mut sandbox, 1);
    let after = sandbox.audio_scalars().as_ptr();
    assert_eq!(
        before, after,
        "the silent scalars are written in place, not reallocated"
    );
    Ok(())
}

#[test]
fn the_canvas_is_fitted_to_the_drivers_texture_limit() -> Result<()> {
    assert_eq!(fit_size([640, 360], 4096), [640, 360], "within the limit");
    assert_eq!(fit_size([0, -5], 4096), [1, 1], "at least a pixel");
    assert_eq!(
        fit_size([5120, 1440], 4096),
        [4096, 1152],
        "a canvas over the limit keeps its shape"
    );
    assert_eq!(fit_size([2048, 9000], 2048), [466, 2048], "either side");
    Ok(())
}

#[test]
fn a_bad_script_uniform_size_is_refused_not_dropped() -> Result<()> {
    let extras = parse_extras(r#"[["a",2],["b",1]]"#).map_err(|e| anyhow!(e))?;
    assert_eq!(extras.len(), 2, "both declared");
    assert!(
        parse_extras(r#"[["a",5],["b",1]]"#).is_err(),
        "dropping `a` would shift `b` onto `a`'s values"
    );
    Ok(())
}

#[test]
fn the_pointer_follows_a_letterboxed_picture() -> Result<()> {
    // A scene pinned to 32x18 shown in a 64x18 canvas: the picture spans
    // canvas x 16..48. The page sends canvas pixels.
    let at = |x: f32, y: f32| strobe_gfx::Mouse {
        mouse: [x, y, 0.0, 0.0],
        click: [0.0; 3],
        muv: [0.0; 2],
        muvc: [0.0; 2],
    };
    let left = canvas_mouse(at(16.0, 9.0), [64, 18], [32, 18]);
    assert!(
        left.mouse[0].abs() < 1e-3,
        "the picture's left edge is x 0: {:?}",
        left.mouse
    );
    assert!(
        left.muv[0].abs() < 1e-3 && (left.muv[1] - 0.5).abs() < 1e-3,
        "muv {:?}",
        left.muv
    );
    let centre = canvas_mouse(at(32.0, 9.0), [64, 18], [32, 18]);
    assert!(
        (centre.mouse[0] - 16.0).abs() < 1e-3,
        "the centre: {:?}",
        centre.mouse
    );
    assert!(
        centre.muvc[0].abs() < 1e-3,
        "muvc centred: {:?}",
        centre.muvc
    );
    let outside = canvas_mouse(at(4.0, 9.0), [64, 18], [32, 18]);
    assert!(
        outside.mouse[0].abs() < 1e-3,
        "clamped to the picture: {:?}",
        outside.mouse
    );
    let mut clicked = at(48.0, 18.0);
    clicked.mouse[2] = -48.0;
    clicked.mouse[3] = -18.0;
    let released = canvas_mouse(clicked, [64, 18], [32, 18]);
    assert!(
        (released.mouse[2] + 32.0).abs() < 1e-3 && (released.mouse[3] + 18.0).abs() < 1e-3,
        "a released click keeps its sign: {:?}",
        released.mouse
    );
    let same = canvas_mouse(at(10.0, 5.0), [32, 18], [32, 18]);
    assert!(
        (same.mouse[0] - 10.0).abs() < 1e-3,
        "no letterbox, no change"
    );
    Ok(())
}

#[test]
fn a_scene_loads_draws_and_its_controls_move_it() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    sandbox.set_audio_source(AudioSource::Silent);
    let shader = "vec4 renderMain() { return vec4(level, 0.0, 0.0, 1.0); }";
    let controls = sandbox
        .load(
            "solid",
            files(&[("main.glsl", shader), ("scene.json", SOLID)]),
            no_assets,
            Vec::new(),
        )
        .map_err(|e| anyhow!(e))?;
    assert!(
        controls.contains("\"VALUE\":[0.5]"),
        "the control and its value: {controls}"
    );
    draw(&mut sandbox, 0);
    let half = centre_red(&sandbox).ok_or_else(|| anyhow!("no pixels"))?;
    assert!(
        (120..=135).contains(&half),
        "level 0.5 draws half red: {half}"
    );

    assert!(sandbox.set_control("level", &[1.0]), "the control is found");
    draw(&mut sandbox, 1);
    let full = centre_red(&sandbox).ok_or_else(|| anyhow!("no pixels"))?;
    assert!(full >= 250, "level 1 draws full red: {full}");
    assert!(
        !sandbox.set_control("missing", &[1.0]),
        "an unknown control is refused"
    );
    Ok(())
}

#[test]
fn a_broken_edit_reports_its_line_and_keeps_the_last_scene() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    let good = "vec4 renderMain() { return vec4(1.0, 0.0, 0.0, 1.0); }";
    sandbox
        .load("edit", files(&[("main.glsl", good)]), no_assets, Vec::new())
        .map_err(|e| anyhow!(e))?;
    let broken = "vec4 renderMain() {\n  return vec4(oops);\n}";
    let error = sandbox
        .load(
            "edit",
            files(&[("main.glsl", broken)]),
            no_assets,
            Vec::new(),
        )
        .err()
        .ok_or_else(|| anyhow!("a broken shader loaded"))?;
    assert!(
        error.contains("main.glsl:2"),
        "the error names the user's line: {error}"
    );
    let bad_json = sandbox.load(
        "edit",
        files(&[("main.glsl", good), ("scene.json", "{ nope")]),
        no_assets,
        Vec::new(),
    );
    assert!(bad_json.is_err(), "bad JSON is an error, not a crash");
    draw(&mut sandbox, 0);
    assert_eq!(
        centre_red(&sandbox),
        Some(255),
        "the last good scene still draws"
    );
    Ok(())
}

#[test]
fn an_edit_keeps_the_values_of_controls_it_did_not_change() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    let shader = "vec4 renderMain() { return vec4(level); }";
    let scene = [("main.glsl", shader), ("scene.json", SOLID)];
    sandbox
        .load("keep", files(&scene), no_assets, Vec::new())
        .map_err(|e| anyhow!(e))?;
    sandbox.set_control("level", &[0.9]);
    let edited = "vec4 renderMain() { return vec4(level * 1.0); }";
    let controls = sandbox
        .load(
            "keep",
            files(&[("main.glsl", edited), ("scene.json", SOLID)]),
            no_assets,
            Vec::new(),
        )
        .map_err(|e| anyhow!(e))?;
    // The value is an f32 widened to f64, so it reads back as 0.8999999761…
    let parsed: serde_json::Value = serde_json::from_str(&controls)?;
    let level = parsed
        .as_array()
        .and_then(|all| all.iter().find(|c| c["NAME"] == "level"))
        .and_then(|c| c["VALUE"][0].as_f64());
    assert!(
        level.is_some_and(|v| (v - 0.9).abs() < 1e-6),
        "the value survived the edit: {controls}"
    );
    Ok(())
}

#[test]
fn script_uniforms_are_declared_at_load_and_set_each_frame() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    let extras = vec![(
        "glow".to_string(),
        extra_type(3).ok_or_else(|| anyhow!("vec3"))?,
    )];
    let shader = "vec4 renderMain() { return vec4(glow, 1.0); }";
    sandbox
        .load("script", files(&[("main.glsl", shader)]), no_assets, extras)
        .map_err(|e| anyhow!(e))?;
    assert_eq!(
        sandbox.extras_json(),
        r#"[["glow",3]]"#,
        "the extras the page sees"
    );
    sandbox.set_script_uniforms(&[1.0, 0.0, 0.0, 0.0]);
    draw(&mut sandbox, 0);
    assert_eq!(
        centre_red(&sandbox),
        Some(255),
        "the script's value reached the shader"
    );
    Ok(())
}

#[test]
fn the_audio_sources_move_the_scalars() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    sandbox.set_audio_source(AudioSource::Synthetic);
    draw(&mut sandbox, 30);
    let synthetic: f32 = sandbox.audio_scalars().iter().sum();
    assert!(synthetic > 0.0, "the synthetic track is not silent");

    sandbox.set_audio_source(AudioSource::Live);
    let tone: Vec<f32> = (0..48_000)
        .map(|i| (i as f32 * 110.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5)
        .collect();
    for (frame, chunk) in tone.chunks(800).enumerate() {
        sandbox.push_samples(chunk);
        draw(&mut sandbox, frame as u64);
    }
    let live: f32 = sandbox.audio_scalars().iter().take(4).sum();
    assert!(live > 0.0, "a pushed tone is heard: {live}");
    Ok(())
}

/// Draws the Shadertoy audio texture across the picture: its spectrum row
/// in red and its waveform row in green, one column per pixel.
const SHADERTOY_AUDIO: &str = "vec4 renderMain() {
    float x = gl_FragCoord.x / RENDERSIZE.x;
    return vec4(texture(strobe_ShadertoyAudio, vec2(x, 0.25)).r,
                texture(strobe_ShadertoyAudio, vec2(x, 0.75)).r, 0.0, 1.0);
}";

/// A 110 Hz tone at half scale, a second of it at 48 kHz.
fn tone() -> Vec<f32> {
    (0..48_000)
        .map(|i| (i as f32 * 110.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5)
        .collect()
}

#[test]
fn silence_draws_shadertoys_silent_texture() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    sandbox.set_audio_source(AudioSource::Silent);
    sandbox
        .load(
            "toy-audio",
            files(&[("main.glsl", SHADERTOY_AUDIO), ("scene.json", "{}")]),
            no_assets,
            Vec::new(),
        )
        .map_err(|e| anyhow!(e))?;
    draw(&mut sandbox, 0);
    let pixels = sandbox.read_output();
    assert!(!pixels.is_empty(), "the scene drew");
    for texel in pixels.as_chunks::<4>().0 {
        let [red, green, _, _] = *texel;
        assert_eq!(red, 0, "a silent spectrum is 0, as on Shadertoy");
        assert_eq!(
            green, 128,
            "a silent waveform sits at its middle, 128, as on Shadertoy"
        );
    }
    Ok(())
}

#[test]
fn live_audio_gives_shadertoy_scenes_the_analysers_own_bytes() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let gl = headless.gl().clone();
    let texts = [("main.glsl", SHADERTOY_AUDIO), ("scene.json", "{}")];
    let mut sandbox = Sandbox::new(gl.clone(), SIZE, 48_000);
    sandbox.set_audio_source(AudioSource::Live);
    sandbox
        .load("toy-audio", files(&texts), no_assets, Vec::new())
        .map_err(|e| anyhow!(e))?;

    // The app's path: the same analyser fed the same samples at the same
    // rate, its bytes uploaded as the app's session uploads them.
    let mut analyzer = strobe_audio::analyzer::Analyzer::new(48_000);
    let samples = tone();
    let frames = samples.chunks(800).take(30).collect::<Vec<_>>();
    let mut heard = None;
    for (frame, chunk) in frames.iter().enumerate() {
        sandbox.push_samples(chunk);
        draw(&mut sandbox, frame as u64);
        analyzer.push(chunk);
        heard = Some(analyzer.analyze(1.0 / 60.0).clone());
    }
    let page = sandbox.read_output();
    let heard = heard.ok_or_else(|| anyhow!("the tone has frames"))?;

    let dir = std::env::temp_dir().join(format!("strobe-web-toy-audio-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    for (name, text) in texts {
        std::fs::write(dir.join(name), text)?;
    }
    let folder = strobe_scene::load::SceneFolder::load(&dir);
    std::fs::remove_dir_all(&dir)?;
    let folder = folder?;
    let caps = Caps::from_info(gl.info());
    let mut player =
        strobe_gfx::ScenePlayer::new(&gl, &caps, &folder, SIZE, strobe_gfx::Options::default())
            .map_err(|e| anyhow!("{e}"))?;
    let controls = strobe_scene::control::ControlBank::new(folder.def.controls.clone())?;
    let mut app_draw = |shadertoy: Option<&[u8]>| {
        player.upload_audio(&strobe_gfx::AudioTextures {
            spectrum: &heard.spectrum,
            level_trail: &heard.level_trail,
            shadertoy,
        });
        player.render(&strobe_gfx::FrameInputs {
            time: 0.0,
            frame: 0,
            mouse: strobe_gfx::Mouse::default(),
            audio: &heard.scalars,
            controls: &controls,
            transitions: &[],
        });
        player.read_output()
    };
    let app = app_draw(Some(&heard.shadertoy));
    let resampled = app_draw(None);

    assert_eq!(
        page, app,
        "the page draws the analyser's bytes as the app does"
    );
    assert_ne!(
        page, resampled,
        "and not the spectrum's unsmoothed resample, which reads otherwise for a tone"
    );
    Ok(())
}

// ---- parity with the app (D554) ------------------------------------------

/// The corpus gate's fixture scenes, which the app's own tests play.
fn fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../strobe-app/tests/corpus-gate/fixtures")
        .join(name)
}

/// A scene folder's text files as the page holds them, by file name.
fn folder_files(dir: &std::path::Path) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let text_file = path
            .extension()
            .is_some_and(|ext| ext == "glsl" || ext == "json" || ext == "js");
        if text_file && let Some(name) = path.file_name() {
            out.push((
                name.to_string_lossy().into_owned(),
                std::fs::read_to_string(&path)?,
            ));
        }
    }
    Ok(out)
}

/// The frame the app's own path draws for `dir` at frame 0: the folder
/// loaded from disk (includes expanded, images decoded from their files)
/// and played by `ScenePlayer`, with no audio.
fn app_frame(gl: &strobe_gfx::gl::Gl, dir: &std::path::Path) -> Result<Vec<u8>> {
    let folder = strobe_scene::load::SceneFolder::load(dir)?;
    let caps = strobe_gfx::Caps::from_info(gl.info());
    let mut player =
        strobe_gfx::ScenePlayer::new(gl, &caps, &folder, SIZE, strobe_gfx::Options::default())
            .map_err(|e| anyhow!("{e}"))?;
    // A MEDIA picture decodes on a thread in the app; wait for it, so the
    // frame does not depend on the disk's speed.
    player.finish_media_loading();
    let controls = strobe_scene::control::ControlBank::new(folder.def.controls.clone())?;
    let audio: Vec<f32> = strobe_scene::audio::SCALARS
        .iter()
        .map(|name| strobe_scene::audio::silent_value(name))
        .collect();
    player.render(&strobe_gfx::FrameInputs {
        time: 0.0,
        frame: 0,
        mouse: strobe_gfx::Mouse::default(),
        audio: &audio,
        controls: &controls,
        transitions: &[],
    });
    Ok(player.read_output())
}

/// The same scene through the sandbox, from its files and the pictures in
/// `assets`.
fn sandbox_frame(
    sandbox: &mut Sandbox,
    dir: &std::path::Path,
    assets: &[(&str, Vec<u8>)],
) -> Result<Vec<u8>> {
    let texts = folder_files(dir)?;
    let file = |name: &str| {
        texts
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, text)| text.clone())
    };
    let asset = |name: &str| {
        assets
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, bytes)| bytes.clone())
    };
    sandbox.set_audio_source(AudioSource::Silent);
    sandbox
        .load("fixture", file, asset, Vec::new())
        .map_err(|e| anyhow!(e))?;
    draw(sandbox, 0);
    Ok(sandbox.read_output())
}

#[test]
fn an_image_the_page_adds_draws_as_the_scene_folders_file_does() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let dir = fixture("media-image.synScene");
    let app = app_frame(headless.gl(), &dir)?;
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    let png = std::fs::read(dir.join("mark.png"))?;
    let with = sandbox_frame(&mut sandbox, &dir, &[("mark.png", png)])?;
    assert_eq!(sandbox.notes_json(), "[]", "nothing is missing");
    assert!(!app.is_empty(), "the app drew a frame");
    assert_eq!(with, app, "the sandbox draws the picture as the app does");

    let without = sandbox_frame(&mut sandbox, &dir, &[])?;
    assert_ne!(without, app, "without the picture the sampler reads black");
    let notes = sandbox.notes_json();
    assert!(
        notes.contains("mark.png") && notes.contains("Add image"),
        "the missing picture is named: {notes}"
    );
    let broken = sandbox_frame(&mut sandbox, &dir, &[("mark.png", vec![1, 2, 3])])?;
    assert_eq!(broken, without, "bytes that are no picture read black too");
    assert!(
        sandbox.notes_json().contains("image `mark`"),
        "and say so: {}",
        sandbox.notes_json()
    );
    Ok(())
}

#[test]
fn an_include_resolves_against_the_scenes_own_files_as_in_the_app() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let dir = fixture("include-file.synScene");
    let app = app_frame(headless.gl(), &dir)?;
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    let frame = sandbox_frame(&mut sandbox, &dir, &[])?;
    assert_eq!(frame, app, "the include expanded, the same picture");

    // Without the included file the include is left for the driver to name.
    let main = std::fs::read_to_string(dir.join("main.glsl"))?;
    let error = sandbox
        .load(
            "fixture",
            files(&[("main.glsl", &main)]),
            no_assets,
            Vec::new(),
        )
        .err()
        .ok_or_else(|| anyhow!("a scene missing its include compiled"))?;
    assert!(
        error.contains("main.glsl"),
        "the error is the user's file's: {error}"
    );
    Ok(())
}

/// This crate's own fixture scenes (W-01), which the corpus gate does not
/// play.
fn own_fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// Every picture in `dir`, as the page holds a visitor's added files.
fn folder_pictures(dir: &std::path::Path) -> Result<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "png")
            && let Some(name) = path.file_name()
        {
            out.push((name.to_string_lossy().into_owned(), std::fs::read(&path)?));
        }
    }
    Ok(out)
}

#[test]
fn cube_faces_the_page_adds_draw_as_the_scene_folders_files_do() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let dir = own_fixture("cube-faces.synScene");
    let app = app_frame(headless.gl(), &dir)?;
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    let held = folder_pictures(&dir)?;
    let all: Vec<(&str, Vec<u8>)> = held
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.clone()))
        .collect();
    let with = sandbox_frame(&mut sandbox, &dir, &all)?;
    assert_eq!(sandbox.notes_json(), "[]", "nothing is missing");
    assert_eq!(with, app, "the sandbox draws the cube map as the app does");

    let five: Vec<(&str, Vec<u8>)> = all
        .iter()
        .filter(|(name, _)| *name != "nz.png")
        .cloned()
        .collect();
    let without = sandbox_frame(&mut sandbox, &dir, &five)?;
    assert_ne!(without, app, "a face short, the cube reads black");
    let notes = sandbox.notes_json();
    assert!(
        notes.contains("cube map `room`")
            && notes.contains("nz.png")
            && notes.contains("Add image"),
        "the missing face is named: {notes}"
    );
    Ok(())
}

#[test]
fn a_media_picture_the_page_adds_shows_as_the_scene_folders_file_does() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let dir = own_fixture("media-still.synScene");
    let app = app_frame(headless.gl(), &dir)?;
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    let png = std::fs::read(dir.join("still.png"))?;
    let with = sandbox_frame(&mut sandbox, &dir, &[("still.png", png)])?;
    assert_eq!(sandbox.notes_json(), "[]", "nothing is missing");
    assert_eq!(with, app, "the sandbox shows the picture as the app does");

    let without = sandbox_frame(&mut sandbox, &dir, &[])?;
    assert_ne!(without, app, "without the picture syn_Media reads black");
    let notes = sandbox.notes_json();
    assert!(
        notes.contains("MEDIA reads still.png") && notes.contains("Add image"),
        "the missing picture is named: {notes}"
    );
    Ok(())
}

#[test]
fn a_script_that_reads_the_picture_gets_the_asynchronous_readback() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    let red = "vec4 renderMain() { return vec4(1.0, 0.0, 0.0, 1.0); }";
    let script = "function update() { setUniform('seen', textureFinalPass(0.5, 0.5)); }";
    sandbox
        .load(
            "readback",
            files(&[("main.glsl", red), ("script.js", script)]),
            no_assets,
            Vec::new(),
        )
        .map_err(|e| anyhow!(e))?;
    assert!(
        sandbox.reads_final_pass(),
        "the script asks for the picture"
    );
    let mut landed = None;
    for frame in 0..30 {
        draw(&mut sandbox, frame);
        if let Some(pixels) = sandbox.final_pass() {
            landed = Some(pixels.to_vec());
            break;
        }
    }
    let pixels = landed.ok_or_else(|| anyhow!("no readback landed in 30 frames"))?;
    assert_eq!(pixels.len(), 64 * 36 * 3, "64x36 RGB, as the app's");
    assert!(
        pixels.chunks(3).all(|rgb| rgb == [255, 0, 0]),
        "the picture, read back: {:?}",
        pixels.get(..6)
    );

    sandbox
        .load("plain", files(&[("main.glsl", red)]), no_assets, Vec::new())
        .map_err(|e| anyhow!(e))?;
    for frame in 0..3 {
        draw(&mut sandbox, frame);
    }
    assert!(
        !sandbox.reads_final_pass() && sandbox.final_pass().is_none(),
        "a scene whose script never asks pays nothing"
    );
    Ok(())
}

#[test]
fn a_preset_captures_the_controls_and_brings_them_back() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    let shader = "vec4 renderMain() { return vec4(level, 0.0, 0.0, 1.0); }";
    sandbox
        .load(
            "presets",
            files(&[("main.glsl", shader), ("scene.json", SOLID)]),
            no_assets,
            Vec::new(),
        )
        .map_err(|e| anyhow!(e))?;
    sandbox.set_control("level", &[0.25]);
    let text = sandbox.capture_preset("quiet").map_err(|e| anyhow!(e))?;
    let saved = strobe_scene::preset::Preset::from_text(&text)?;
    assert_eq!(saved.name, "quiet", "named: {text}");
    assert!(
        saved.scene.contains_key("level") && saved.channels.meta && !saved.channels.media,
        "the scene's control and the meta channel, as the app saves (D841): {text}"
    );

    sandbox.set_control("level", &[1.0]);
    let problems = sandbox
        .apply_preset(&text, no_assets)
        .map_err(|e| anyhow!(e))?;
    assert!(problems.is_empty(), "everything applied: {problems:?}");
    let controls: serde_json::Value = serde_json::from_str(&sandbox.controls_json())?;
    let level = controls[0]["VALUE"][0].as_f64();
    assert!(
        level.is_some_and(|v| (v - 0.25).abs() < 1e-6),
        "the preset's value is the target again: {controls}"
    );

    let foreign = r#"{"name":"x","scene":{"gone":1.0},"meta":{"brightness":0.2}}"#;
    let problems = sandbox
        .apply_preset(foreign, no_assets)
        .map_err(|e| anyhow!(e))?;
    assert_eq!(
        problems.len(),
        1,
        "a control the scene lacks is reported; the meta value is taken: {problems:?}"
    );
    let meta: serde_json::Value = serde_json::from_str(&sandbox.meta_json())?;
    let brightness = meta
        .as_array()
        .and_then(|all| all.iter().find(|c| c["NAME"] == "brightness"))
        .and_then(|c| c["VALUE"][0].as_f64());
    assert!(
        brightness.is_some_and(|v| (v - 0.5).abs() > 0.01),
        "an old preset's brightness is converted and applied (D578): {meta}"
    );
    assert!(
        !meta.to_string().contains("palette_amount"),
        "the player has no palettes, so it offers no amount of one (D1270): {meta}"
    );
    assert!(
        sandbox.capture_preset("../escape").is_err(),
        "a name that is no file name is refused"
    );
    assert!(
        sandbox.apply_preset("{ nope", no_assets).is_err(),
        "bad JSON is an error"
    );
    Ok(())
}

/// A scene with numbers worth a control and none yet.
const BARS: &str = "vec4 renderMain() {\n    \
    float w = sin(_uv.x * 12.0 + TIME * 2.0);\n    \
    vec3 c = mix(vec3(0.9, 0.2, 0.1), vec3(0.1, 0.3, 0.9), 0.5 + 0.5 * w);\n    \
    return vec4(c, 1.0);\n}\n";

/// Runs a generation to its end, a step at a time as the page does.
fn generate_steps(
    sandbox: &mut Sandbox,
    pairs: &[(&str, &str)],
    between: &mut dyn FnMut(&mut Sandbox),
) -> Result<Value> {
    sandbox
        .generate_start("scene", files(pairs), no_assets)
        .map_err(|e| anyhow!(e))?;
    for _ in 0..50_000_000_u64 {
        let answer: Value =
            serde_json::from_str(&sandbox.generate_step().map_err(|e| anyhow!(e))?)?;
        if answer["state"] == "done" {
            return Ok(answer);
        }
        between(sandbox);
    }
    bail!("the generation never finished")
}

/// What the review sends when a person changes nothing.
fn all_kept(review: &Value) -> Value {
    let kept = review["kept"].as_array().cloned().unwrap_or_default();
    Value::Array(
        kept.iter()
            .map(|control| {
                json!({
                    "candidate": control["candidate"],
                    "name": control["name"],
                    "context": control["context"],
                    "min": control["min"][0],
                    "max": control["max"][0],
                })
            })
            .collect(),
    )
}

fn names(review: &Value) -> Vec<String> {
    review["kept"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|control| control["name"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn the_sandbox_proposes_and_writes_what_the_apps_engine_does() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let pairs = [
        ("main.glsl", BARS),
        ("scene.json", "{ \"TITLE\": \"Bars\" }\n"),
    ];
    let folder = SceneFolder::from_files("scene", files(&pairs))?;
    let app = generate(gl, &caps, &folder, &GenerateOptions::default())?;
    assert!(!app.report.kept.is_empty(), "this scene gets controls");
    let wanted = rewritten_files(&app, Some("{ \"TITLE\": \"Bars\" }\n"))?;

    let mut sandbox = Sandbox::new(gl.clone(), SIZE, 48_000);
    let review = generate_steps(&mut sandbox, &pairs, &mut |_| {})?;
    let mut listed = names(&review);
    listed.sort();
    let mut kept = app.report.kept.clone();
    kept.sort();
    assert_eq!(listed, kept, "the same controls");
    assert!(
        review["fidelity"].as_f64().is_some_and(|f| f < 0.001),
        "it says how faithful they are: {review}"
    );

    let text = sandbox
        .generate_apply("scene", files(&pairs), &all_kept(&review).to_string())
        .map_err(|e| anyhow!(e))?;
    let written: Value = serde_json::from_str(&text)?;
    for (name, content) in &wanted {
        assert_eq!(
            written[name.as_str()].as_str(),
            Some(content.as_str()),
            "{name} is byte for byte what the app's copy holds"
        );
    }
    Ok(())
}

#[test]
fn a_scene_folders_picture_and_the_pages_are_measured_alike() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let dir = fixture("media-image.synScene");
    let app = generate(
        gl,
        &caps,
        &SceneFolder::load(&dir)?,
        &GenerateOptions::default(),
    )?;
    let main = std::fs::read_to_string(dir.join("main.glsl"))?;
    let json = std::fs::read_to_string(dir.join("scene.json"))?;
    let mark = std::fs::read(dir.join("mark.png"))?;
    let pairs = [("main.glsl", main.as_str()), ("scene.json", json.as_str())];

    let mut sandbox = Sandbox::new(gl.clone(), SIZE, 48_000);
    sandbox
        .generate_start("media-image", files(&pairs), |name: &str| {
            (name == "mark.png").then(|| mark.clone())
        })
        .map_err(|e| anyhow!(e))?;
    // Bounded, as `generate_steps` is: a job that never ends fails the test
    // instead of hanging CI.
    let mut review = None;
    for _ in 0..50_000_000_u64 {
        let answer: Value =
            serde_json::from_str(&sandbox.generate_step().map_err(|e| anyhow!(e))?)?;
        if answer["state"] == "done" {
            review = Some(answer);
            break;
        }
    }
    let review = review.ok_or_else(|| anyhow!("the generation never finished"))?;
    let mut listed = names(&review);
    listed.sort();
    let mut kept = app.report.kept.clone();
    kept.sort();
    assert_eq!(listed, kept, "the picture was there for both: {review}");
    Ok(())
}

#[test]
fn generating_between_frames_leaves_the_live_scene_as_it_would_have_been() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let gl = headless.gl();
    // Feedback: a live pass whose targets or bindings were disturbed would
    // carry the damage from frame to frame.
    let dir = fixture("feedback.synScene");
    let main = std::fs::read_to_string(dir.join("main.glsl"))?;
    let json = std::fs::read_to_string(dir.join("scene.json"))?;
    let live = [("main.glsl", main.as_str()), ("scene.json", json.as_str())];

    let play = |generating: bool| -> Result<Vec<u8>> {
        let mut sandbox = Sandbox::new(gl.clone(), SIZE, 48_000);
        sandbox
            .load("feedback", files(&live), no_assets, Vec::new())
            .map_err(|e| anyhow!(e))?;
        if generating {
            sandbox
                .generate_start("bars", files(&[("main.glsl", BARS)]), no_assets)
                .map_err(|e| anyhow!(e))?;
        }
        for frame in 0..40 {
            draw(&mut sandbox, frame);
            if sandbox.generate_running() {
                sandbox.generate_step().map_err(|e| anyhow!(e))?;
            }
        }
        Ok(sandbox.read_output())
    };
    let alone = play(false)?;
    let beside = play(true)?;
    assert!(alone.iter().any(|byte| *byte != 0), "the scene draws");
    assert_eq!(alone, beside, "the same picture, byte for byte");
    Ok(())
}

#[test]
fn cancelling_leaves_the_scene_as_it_was_and_frees_what_was_made() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let gl = headless.gl();
    let mut sandbox = Sandbox::new(gl.clone(), SIZE, 48_000);
    let pairs = [("main.glsl", BARS)];
    sandbox
        .load("bars", files(&pairs), no_assets, Vec::new())
        .map_err(|e| anyhow!(e))?;
    draw(&mut sandbox, 0);
    let controls = sandbox.controls_json();
    let objects = gl.live_objects();

    sandbox
        .generate_start("bars", files(&pairs), no_assets)
        .map_err(|e| anyhow!(e))?;
    for _ in 0..12 {
        sandbox.generate_step().map_err(|e| anyhow!(e))?;
    }
    assert!(
        sandbox.generate_running(),
        "still going after a dozen steps"
    );
    assert!(
        gl.live_objects() > objects,
        "the run holds a compiled scene while it goes"
    );
    sandbox.generate_cancel();
    assert!(!sandbox.generate_running(), "stopped");
    assert_eq!(gl.live_objects(), objects, "everything it made is gone");
    assert_eq!(
        sandbox.controls_json(),
        controls,
        "the controls are as they were"
    );
    assert!(
        sandbox.generate_step().is_err(),
        "a step with nothing running is refused, not a panic"
    );
    draw(&mut sandbox, 1);
    assert!(
        sandbox.read_output().iter().any(|byte| *byte != 0),
        "the scene plays on"
    );
    Ok(())
}

#[test]
fn a_scene_with_controls_keeps_them_and_gets_new_ones_beside_them() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let shader = "vec4 renderMain() {\n    \
        float w = sin(_uv.x * 12.0 + TIME * 2.0);\n    \
        return vec4(vec3(0.9, 0.2, 0.1) * level * (0.5 + 0.5 * w), 1.0);\n}\n";
    let pairs = [("main.glsl", shader), ("scene.json", SOLID)];
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    sandbox
        .load("mine", files(&pairs), no_assets, Vec::new())
        .map_err(|e| anyhow!(e))?;
    assert_eq!(sandbox.authored_controls(), 1, "a person wrote this one");

    let review = generate_steps(&mut sandbox, &pairs, &mut |_| {})?;
    assert!(!names(&review).is_empty(), "new controls are proposed");
    assert!(
        !names(&review).contains(&"level".to_string()),
        "under new names: {review}"
    );
    let text = sandbox
        .generate_apply("mine", files(&pairs), &all_kept(&review).to_string())
        .map_err(|e| anyhow!(e))?;
    let written: Value = serde_json::from_str(&text)?;
    let json = written["scene.json"].as_str().unwrap_or("");
    let main = written["main.glsl"].as_str().unwrap_or("");
    assert!(
        json.contains("\"NAME\":\"level\""),
        "the old one stays: {json}"
    );
    let controls = sandbox
        .load(
            "mine",
            files(&[("main.glsl", main), ("scene.json", json)]),
            no_assets,
            Vec::new(),
        )
        .map_err(|e| anyhow!(e))?;
    assert!(
        controls.contains("level"),
        "it compiles with both: {controls}"
    );
    for name in names(&review) {
        assert!(
            controls.contains(&name),
            "{name} is in the panel: {controls}"
        );
    }
    Ok(())
}

#[test]
fn a_scene_that_does_not_compile_is_said_not_to_and_nothing_runs_on() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    let pairs = [(
        "main.glsl",
        "vec4 renderMain() {\n    return vec4(notDeclared * 2.0, 1.0);\n}\n",
    )];
    sandbox
        .generate_start("broken", files(&pairs), no_assets)
        .map_err(|e| anyhow!(e))?;
    let mut failure = None;
    for _ in 0..50_000_000_u64 {
        match sandbox.generate_step() {
            Ok(_) => {}
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
    }
    let failure = failure.ok_or_else(|| anyhow!("it should have failed"))?;
    assert!(
        failure.contains("does not compile") && failure.contains("main.glsl:2"),
        "it says so, on the person's line: {failure}"
    );
    assert!(!sandbox.generate_running(), "the run is over");

    assert!(
        sandbox
            .generate_start(
                "bad",
                files(&[("main.glsl", BARS), ("scene.json", "{ nope")]),
                no_assets
            )
            .is_err(),
        "a scene.json that does not parse cannot start"
    );
    Ok(())
}

#[test]
fn a_scene_where_nothing_matters_proposes_nothing() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    // The number is real and never reaches the picture.
    let shader = "vec4 renderMain() {\n    \
        float unused = sin(_uv.x * 7.0);\n    \
        return vec4(0.0, 0.0, 0.0, 1.0 + unused * 0.0);\n}\n";
    let review = generate_steps(&mut sandbox, &[("main.glsl", shader)], &mut |_| {})?;
    assert!(names(&review).is_empty(), "nothing to offer: {review}");
    assert!(
        review["kept"].as_array().is_some_and(Vec::is_empty),
        "an empty list, not a missing one: {review}"
    );
    Ok(())
}

#[test]
fn a_script_scene_is_measured_with_its_uniforms_declared() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    let shader = "vec4 renderMain() {\n    \
        float w = sin(_uv.x * 12.0 + pulse);\n    \
        return vec4(vec3(0.9, 0.2, 0.1) * (0.5 + 0.5 * w), 1.0);\n}\n";
    let script = "function update(dt) {\n  setUniform(\"pulse\", TIME);\n}\n";
    let pairs = [("main.glsl", shader), ("script.js", script)];
    let review = generate_steps(&mut sandbox, &pairs, &mut |_| {})?;
    assert!(
        !names(&review).is_empty(),
        "the shader compiled without its script running: {review}"
    );
    Ok(())
}

#[test]
fn a_review_drops_renames_and_re_ranges_and_refuses_a_changed_scene() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    let pairs = [("main.glsl", BARS)];
    let review = generate_steps(&mut sandbox, &pairs, &mut |_| {})?;
    let kept = review["kept"].as_array().cloned().unwrap_or_default();
    let slider = kept
        .iter()
        .find(|control| control["default"].as_array().is_some_and(|d| d.len() == 1))
        .ok_or_else(|| anyhow!("a slider among {review}"))?;
    let choice = json!([{
        "candidate": slider["candidate"],
        "name": "wave_amount",
        "context": slider["context"],
        "min": 0.5,
        "max": 40.0,
    }]);
    let text = sandbox
        .generate_apply("scene", files(&pairs), &choice.to_string())
        .map_err(|e| anyhow!(e))?;
    let written: Value = serde_json::from_str(&text)?;
    let json = written["scene.json"].as_str().unwrap_or("");
    let main = written["main.glsl"].as_str().unwrap_or("");
    assert!(json.contains("wave_amount"), "the new name: {json}");
    assert!(json.contains("40"), "the range chosen: {json}");
    assert_eq!(
        json.matches("\"NAME\"").count(),
        1,
        "only the one kept: {json}"
    );
    assert!(main.contains("wave_amount"), "the shader reads it: {main}");
    assert_eq!(main.lines().count(), BARS.lines().count(), "no line moved");
    sandbox
        .load(
            "scene",
            files(&[("main.glsl", main), ("scene.json", json)]),
            no_assets,
            Vec::new(),
        )
        .map_err(|e| anyhow!(e))?;

    let bad_name = json!([{
        "candidate": slider["candidate"],
        "name": "not a name",
        "context": slider["context"],
        "min": 0.0,
        "max": 1.0,
    }]);
    assert!(
        sandbox
            .generate_apply("scene", files(&pairs), &bad_name.to_string())
            .is_err_and(|e| e.contains("cannot be a control's name")),
        "a name the scene cannot declare is refused"
    );
    let changed = "vec4 renderMain() {\n    return vec4(1.0);\n}\n";
    assert!(
        sandbox
            .generate_apply(
                "scene",
                files(&[("main.glsl", changed)]),
                &choice.to_string()
            )
            .is_err_and(|e| e.contains("generate them again")),
        "a scene changed since it was measured is refused"
    );
    Ok(())
}

/// Runs Generate controls in the sandbox on the scene in `dir` with the
/// pictures in `held`, to the end, and returns the review.
fn generate_held(
    sandbox: &mut Sandbox,
    dir: &std::path::Path,
    held: &[(String, Vec<u8>)],
) -> Result<Value> {
    let texts = folder_files(dir)?;
    let file = |name: &str| {
        texts
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, text)| text.clone())
    };
    let asset = |name: &str| {
        held.iter()
            .find(|(n, _)| n == name)
            .map(|(_, bytes)| bytes.clone())
    };
    sandbox
        .generate_start("fixture", file, asset)
        .map_err(|e| anyhow!(e))?;
    for _ in 0..50_000_000_u64 {
        let answer: Value =
            serde_json::from_str(&sandbox.generate_step().map_err(|e| anyhow!(e))?)?;
        if answer["state"] == "done" {
            return Ok(answer);
        }
    }
    bail!("the generation never finished")
}

/// What the app's `generate` proposes for the folder in `dir`, in the
/// review's own fields, for comparing with the sandbox's whole.
fn app_review(gl: &strobe_gfx::gl::Gl, dir: &std::path::Path) -> Result<Value> {
    let caps = Caps::from_info(gl.info());
    let app = generate(
        gl,
        &caps,
        &SceneFolder::load(dir)?,
        &GenerateOptions {
            merge: true,
            ..GenerateOptions::default()
        },
    )?;
    let report = &app.report;
    let review = json!({
        "candidates": report.candidates.len(),
        "fidelity": report.fidelity,
        "kept": report.kept_controls(),
        "suggestions": report.suggestion_lines(),
    });
    // Written as text and read back, as the sandbox's review is: serde_json's
    // reading of a float can differ from its value in the last place.
    Ok(serde_json::from_str(&review.to_string())?)
}

/// The fields of a sandbox review that [`app_review`] gives.
fn measured(review: &Value) -> Value {
    json!({
        "candidates": review["candidates"],
        "fidelity": review["fidelity"],
        "kept": review["kept"],
        "suggestions": review["suggestions"],
    })
}

/// D840: a scene that reads a cube map or a still `MEDIA` picture is measured
/// with the pictures the page holds, as the app's `generate` measures it with
/// the folder's: the same candidates, scores, names and fidelity. Without
/// them the scores differ, so the pictures are what made it the same.
#[test]
fn generate_measures_cube_faces_and_a_media_still_as_the_app_does() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let gl = headless.gl();
    for name in ["cube-faces.synScene", "media-zoom.synScene"] {
        let dir = own_fixture(name);
        let app = app_review(gl, &dir)?;
        assert!(
            app["kept"].as_array().is_some_and(|kept| !kept.is_empty()),
            "{name}: the app proposes controls: {app}"
        );
        let mut sandbox = Sandbox::new(gl.clone(), SIZE, 48_000);
        let held = folder_pictures(&dir)?;
        let with = measured(&generate_held(&mut sandbox, &dir, &held)?);
        assert_eq!(with, app, "{name}: the same proposal, scores and all");
        let without = measured(&generate_held(&mut sandbox, &dir, &[])?);
        assert_ne!(
            without, app,
            "{name}: measured black, the proposal is not the app's"
        );
    }
    Ok(())
}

/// What the app's session and its output post stage draw for `folder` after
/// `frames` frames, with the meta controls written by `meta` before the first
/// and silent audio: the order of `Session::advance` and `App::apply_post`
/// (D184, D489, D578), with transitions seeded as the sandbox seeds them.
fn app_meta_frame(
    gl: &strobe_gfx::gl::Gl,
    folder: &SceneFolder,
    meta_writes: &[(&str, &[f32])],
    frames: u64,
    media: Option<std::path::PathBuf>,
) -> Result<Vec<u8>> {
    let caps = Caps::from_info(gl.info());
    let mut player =
        strobe_gfx::ScenePlayer::new(gl, &caps, folder, SIZE, strobe_gfx::Options::default())
            .map_err(|e| anyhow!("{e}"))?;
    if let Some(path) = media {
        player.choose_media(Some(strobe_gfx::MediaRequest::for_path(path)));
    }
    player.finish_media_loading();
    let mut controls = strobe_scene::control::ControlBank::new(folder.def.controls.clone())?;
    let mut meta = strobe_scene::meta::bank()?;
    for (name, values) in meta_writes {
        let index = meta
            .find(name)
            .ok_or_else(|| anyhow!("no meta control `{name}`"))?;
        if meta
            .defs()
            .get(index)
            .is_some_and(|def| matches!(def.kind, strobe_scene::control::ControlKind::Bang(_)))
        {
            meta.press(index);
        } else {
            meta.set(index, None, values);
        }
    }
    let mut transitions = strobe_scene::transition::Transitions::new(&folder.def, 0);
    let audio: Vec<f32> = strobe_scene::audio::SCALARS
        .iter()
        .map(|name| strobe_scene::audio::silent_value(name))
        .collect();
    let mut post = strobe_gfx::Post::new(gl, &caps, SIZE).map_err(|e| anyhow!("{e}"))?;
    let mut posted = false;
    let dt = 1.0 / 60.0;
    for frame in 0..frames {
        controls.tick(dt);
        meta.tick(dt);
        let values = strobe_scene::meta::MetaValues::read(&meta);
        if values.transition && transitions.can_change() {
            transitions.fire();
        }
        player.set_fill(values.fit_or_fill);
        transitions.step(dt);
        player.render(&strobe_gfx::FrameInputs {
            time: frame as f32 / 60.0,
            frame,
            mouse: strobe_gfx::Mouse::default(),
            audio: &audio,
            controls: &controls,
            transitions: transitions.values(),
        });
        posted = post
            .apply(player.output_texture(), &values)
            .map_err(|e| anyhow!("{e}"))?;
    }
    Ok(if posted {
        post.read_output()
    } else {
        player.read_output()
    })
}

/// The sandbox's picture after `frames` frames of `pairs`, with the meta
/// controls written before the first.
fn sandbox_meta_frame(
    sandbox: &mut Sandbox,
    pairs: &[(&str, &str)],
    meta_writes: &[(&str, &[f32])],
    frames: u64,
) -> Result<Vec<u8>> {
    sandbox.set_audio_source(AudioSource::Silent);
    sandbox
        .load("meta", files(pairs), no_assets, Vec::new())
        .map_err(|e| anyhow!(e))?;
    for (name, values) in meta_writes {
        assert!(sandbox.set_meta(name, values), "a meta control `{name}`");
    }
    for frame in 0..frames {
        draw(sandbox, frame);
    }
    Ok(sandbox.read_output())
}

/// An asymmetric picture, so a mirror, a hue turn or Limit Colors each change
/// it.
const RAMP: &str =
    "vec4 renderMain() { return vec4(_uv.x, _uv.y, 0.3 + 0.4 * _uv.x * _uv.y, 1.0); }";

#[test]
fn the_meta_stage_draws_what_the_apps_post_stage_draws() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let gl = headless.gl();
    let pairs = [("main.glsl", RAMP)];
    let folder = SceneFolder::from_files("meta", files(&pairs))?;
    let looks: [&[(&str, &[f32])]; 4] = [
        &[],
        &[("invert", &[1.0]), ("vert_mirror", &[1.0])],
        &[
            ("hue", &[0.75]),
            ("saturation", &[0.3]),
            ("brightness", &[0.7]),
        ],
        &[
            ("limit_colors", &[1.0]),
            ("hor_mirror", &[1.0]),
            ("contrast", &[0.6]),
            ("gamma", &[0.4]),
            ("master", &[0.8]),
        ],
    ];
    let mut seen = Vec::new();
    for look in looks {
        let app = app_meta_frame(gl, &folder, look, 3, None)?;
        let mut sandbox = Sandbox::new(gl.clone(), SIZE, 48_000);
        let ours = sandbox_meta_frame(&mut sandbox, &pairs, look, 3)?;
        assert_eq!(ours, app, "{look:?}: byte for byte the app's picture");
        seen.push(ours);
    }
    for (index, picture) in seen.iter().enumerate().skip(1) {
        assert_ne!(
            Some(picture),
            seen.first(),
            "look {index} changes the picture"
        );
    }
    // A name used before D578 still reaches its control.
    let mut sandbox = Sandbox::new(gl.clone(), SIZE, 48_000);
    let old = sandbox_meta_frame(&mut sandbox, &pairs, &[("horizontal_mirror", &[1.0])], 1)?;
    let new = app_meta_frame(gl, &folder, &[("vert_mirror", &[1.0])], 1, None)?;
    assert_eq!(old, new, "`horizontal_mirror` is `vert_mirror`");
    Ok(())
}

#[test]
fn fit_or_fill_and_transition_act_on_the_scene_as_in_the_app() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let gl = headless.gl();
    let json =
        r#"{ "HARD_TRANSITIONS": [ { "UNIFORM": "look", "VALUES": [0.1, 0.4, 0.7, 1.0] } ] }"#;
    let shader = "vec4 renderMain() { return vec4(_Fit_or_Fill, look, 0.5, 1.0); }";
    let pairs = [("main.glsl", shader), ("scene.json", json)];
    let folder = SceneFolder::from_files("meta", files(&pairs))?;
    let mut pictures = Vec::new();
    for look in [
        &[][..],
        &[("fit_or_fill", &[0.0][..])][..],
        &[("transition", &[][..])][..],
    ] {
        let app = app_meta_frame(gl, &folder, look, 2, None)?;
        let mut sandbox = Sandbox::new(gl.clone(), SIZE, 48_000);
        let ours = sandbox_meta_frame(&mut sandbox, &pairs, look, 2)?;
        assert_eq!(ours, app, "{look:?}: byte for byte the app's picture");
        pictures.push(ours);
    }
    let red = |p: &Vec<u8>| p.first().copied();
    let green = |p: &Vec<u8>| p.get(1).copied();
    assert_eq!(red(&pictures[0]), Some(255), "Fill is on by default");
    assert_eq!(
        red(&pictures[1]),
        Some(0),
        "Fit or Fill off reaches the scene"
    );
    assert_ne!(
        green(&pictures[2]),
        green(&pictures[0]),
        "Transition jumped the hard transition to another value"
    );
    Ok(())
}

#[test]
fn reactivity_and_audio_speed_scale_the_live_analyser_as_the_apps_capture() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let rate = 48_000_u32;
    let tone: Vec<f32> = (0..rate as usize / 60)
        .map(|i| 0.5 * (std::f32::consts::TAU * 110.0 * i as f32 / rate as f32).sin())
        .collect();
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, rate);
    sandbox
        .load(
            "audio",
            files(&[("main.glsl", RAMP)]),
            no_assets,
            Vec::new(),
        )
        .map_err(|e| anyhow!(e))?;
    sandbox.set_audio_source(AudioSource::Live);
    assert!(sandbox.set_meta("reactivity", &[0.25]), "reactivity");
    assert!(sandbox.set_meta("audio_speed", &[1.0]), "audio speed");
    // The app's capture runs the analyser with the panel's gain (1) times
    // the meta's, through the curve.
    let mut app = strobe_audio::analyzer::Analyzer::new(rate);
    let mut neutral = strobe_audio::analyzer::Analyzer::new(rate);
    for frame in 0..30 {
        sandbox.push_samples(&tone);
        draw(&mut sandbox, frame);
        if frame == 0 {
            // The sandbox, like the app, hears last frame's meta values: the
            // first frame ran at the neutral gains.
            app.set_reactivity(1.0);
            app.set_audio_speed(1.0);
        } else {
            app.set_reactivity(strobe_scene::meta::curve::gain(0.25));
            app.set_audio_speed(strobe_scene::meta::curve::gain(1.0));
        }
        app.push(&tone);
        neutral.push(&tone);
        let expected = app.analyze(1.0 / 60.0);
        let plain = neutral.analyze(1.0 / 60.0);
        assert_eq!(
            sandbox.audio_scalars(),
            &expected.scalars[..],
            "frame {frame}: the app's scalars"
        );
        if frame == 29 {
            assert_ne!(
                &plain.scalars, &expected.scalars,
                "the gains changed what the scene hears"
            );
        }
    }
    Ok(())
}

#[test]
fn a_presets_media_channel_shows_the_pages_picture_as_the_app_shows_the_file() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let gl = headless.gl();
    let dir = own_fixture("media-still.synScene");
    let png = std::fs::read(dir.join("still.png"))?;
    // A scene with no MEDIA of its own: the preset's picture is the operator's
    // choice, as in the app.
    let shader = "vec4 renderMain() { return vec4(texture(syn_Media, _uv).rgb * 0.8 + 0.2 * syn_MediaType, 1.0); }";
    let pairs = [("main.glsl", shader)];
    let folder = SceneFolder::from_files("media", files(&pairs))?;
    let app = app_meta_frame(gl, &folder, &[], 1, Some(dir.join("still.png")))?;

    let mut sandbox = Sandbox::new(gl.clone(), SIZE, 48_000);
    let held = |name: &str| (name == "still.png").then(|| png.clone());
    sandbox.set_audio_source(AudioSource::Silent);
    sandbox
        .load("media", files(&pairs), held, Vec::new())
        .map_err(|e| anyhow!(e))?;
    let preset = r#"{"name":"lit","meta_format":2,"channels":{"scene":true,"meta":true,"media":true},"scene":{},"meta":{},"media":"loops/still.png"}"#;
    let problems = sandbox.apply_preset(preset, held).map_err(|e| anyhow!(e))?;
    assert!(problems.is_empty(), "applied: {problems:?}");
    draw(&mut sandbox, 0);
    assert_eq!(
        sandbox.read_output(),
        app,
        "the app's picture behind syn_Media"
    );

    let captured = sandbox.capture_preset("again").map_err(|e| anyhow!(e))?;
    let saved = strobe_scene::preset::Preset::from_text(&captured)?;
    assert!(
        saved.channels.media && saved.media.as_deref() == Some("still.png"),
        "a preset saved now carries it: {captured}"
    );
    // A compile keeps it; a picture the page lacks is named.
    sandbox
        .load("media", files(&pairs), held, Vec::new())
        .map_err(|e| anyhow!(e))?;
    draw(&mut sandbox, 0);
    assert_eq!(sandbox.read_output(), app, "still there after a compile");
    sandbox
        .load("media", files(&pairs), no_assets, Vec::new())
        .map_err(|e| anyhow!(e))?;
    assert!(
        sandbox.notes_json().contains("still.png"),
        "the missing picture is named: {}",
        sandbox.notes_json()
    );
    sandbox.forget_media();
    let plain = sandbox.capture_preset("plain").map_err(|e| anyhow!(e))?;
    assert!(
        !strobe_scene::preset::Preset::from_text(&plain)?
            .channels
            .media,
        "a scene opened afresh has no media choice"
    );
    Ok(())
}

#[test]
fn a_different_scene_starts_at_its_own_defaults_and_an_edit_keeps_them() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let shader = "vec4 renderMain() { return vec4(level, 0.0, 0.0, 1.0); }";
    let other = "vec4 renderMain() { return vec4(level, 1.0, 0.0, 1.0); }";
    let broken = "vec4 renderMain() { return nope; }";
    let mut sandbox = Sandbox::new(headless.gl().clone(), SIZE, 48_000);
    let load = |sandbox: &mut Sandbox, title: &str, shader: &str| {
        sandbox
            .load(
                title,
                files(&[("main.glsl", shader), ("scene.json", SOLID)]),
                no_assets,
                Vec::new(),
            )
            .map_err(|e| anyhow!(e))
    };
    load(&mut sandbox, "one", shader)?;
    assert!(sandbox.set_control("level", &[1.0]), "moved");
    load(&mut sandbox, "one", other)?;
    draw(&mut sandbox, 0);
    assert_eq!(centre_red(&sandbox), Some(255), "an edit keeps the slider");

    // Another scene that declares the same control. Its first compile fails,
    // which must not make the fixed one an edit of the old scene.
    sandbox.forget_controls();
    assert!(load(&mut sandbox, "two", broken).is_err(), "broken");
    load(&mut sandbox, "two", shader)?;
    draw(&mut sandbox, 1);
    assert_eq!(
        centre_red(&sandbox),
        Some(128),
        "the new scene opens at its own default"
    );
    Ok(())
}

/// A scene whose picture shows a smoothed slider mid-ease, a speed control's
/// position and a bang counter's count, the state a lost context must not
/// lose (D842).
const STATEFUL_JSON: &str = r#"{ "CONTROLS": [
    { "NAME": "level", "TYPE": "slider smooth", "MIN": 0, "MAX": 1, "DEFAULT": 0, "PARAMS": 0.03 },
    { "NAME": "drift", "TYPE": "slider speed", "MIN": 0, "MAX": 1, "DEFAULT": 0 },
    { "NAME": "hits", "TYPE": "bang counter", "MIN": 0, "MAX": 1 }
] }"#;
const STATEFUL: &str = "vec4 renderMain() { return vec4(level, fract(drift), hits / 8.0, 1.0); }";

#[test]
fn a_lost_context_comes_back_with_the_controls_as_they_were_and_no_bang_pressed() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let gl = headless.gl();
    let pairs = [("main.glsl", STATEFUL), ("scene.json", STATEFUL_JSON)];
    let start = |sandbox: &mut Sandbox| -> Result<()> {
        sandbox.set_audio_source(AudioSource::Silent);
        sandbox
            .load("state", files(&pairs), no_assets, Vec::new())
            .map_err(|e| anyhow!(e))?;
        sandbox.set_control("level", &[1.0]);
        sandbox.set_control("drift", &[0.37]);
        sandbox.set_control("hits", &[]);
        sandbox.set_meta("invert", &[1.0]);
        for frame in 0..10 {
            if frame == 4 {
                sandbox.set_control("hits", &[]);
            }
            draw(sandbox, frame);
        }
        Ok(())
    };
    let finish = |sandbox: &mut Sandbox| -> Vec<u8> {
        for frame in 10..14 {
            draw(sandbox, frame);
        }
        sandbox.read_output()
    };

    let mut alone = Sandbox::new(gl.clone(), SIZE, 48_000);
    start(&mut alone)?;
    let wanted_controls = alone.controls_json();
    let wanted = finish(&mut alone);

    let mut lost = Sandbox::new(gl.clone(), SIZE, 48_000);
    start(&mut lost)?;
    lost.lose();
    assert_eq!(
        lost.controls_json(),
        wanted_controls,
        "the held controls are shown meanwhile"
    );
    lost.rebind(gl.clone());
    lost.load("state", files(&pairs), no_assets, Vec::new())
        .map_err(|e| anyhow!(e))?;
    assert_eq!(
        lost.controls_json(),
        wanted_controls,
        "the targets as they were"
    );
    let restored = finish(&mut lost);
    assert_eq!(
        restored, wanted,
        "the same picture: smoothing, speed, count and meta carried, no bang"
    );

    // What the page did before D842: a new engine, every value replayed
    // through set_control. The bang counts once more, the smoothing and the
    // speed start over.
    let mut replayed = Sandbox::new(gl.clone(), SIZE, 48_000);
    replayed.set_audio_source(AudioSource::Silent);
    replayed
        .load("state", files(&pairs), no_assets, Vec::new())
        .map_err(|e| anyhow!(e))?;
    let values: Value = serde_json::from_str(&wanted_controls)?;
    for control in values.as_array().into_iter().flatten() {
        let name = control["NAME"].as_str().unwrap_or_default();
        let numbers: Vec<f32> = control["VALUE"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_f64().map(|v| v as f32))
            .collect();
        replayed.set_control(name, &numbers);
    }
    replayed.set_meta("invert", &[1.0]);
    let old_way = finish(&mut replayed);
    assert_ne!(old_way, wanted, "replaying values is not a restore");
    Ok(())
}

#[test]
fn a_bang_pressed_while_the_context_is_gone_lands_when_the_scene_is_back() -> Result<()> {
    let Some(headless) = headless()? else {
        return Ok(());
    };
    let gl = headless.gl();
    let pairs = [("main.glsl", STATEFUL), ("scene.json", STATEFUL_JSON)];
    let start = |sandbox: &mut Sandbox| -> Result<()> {
        sandbox.set_audio_source(AudioSource::Silent);
        sandbox
            .load("state", files(&pairs), no_assets, Vec::new())
            .map_err(|e| anyhow!(e))?;
        sandbox.set_control("hits", &[]);
        for frame in 0..6 {
            draw(sandbox, frame);
        }
        Ok(())
    };
    let finish = |sandbox: &mut Sandbox| -> (String, Vec<u8>) {
        for frame in 6..10 {
            draw(sandbox, frame);
        }
        (sandbox.control_outputs_json(), sandbox.read_output())
    };

    // Pressed with the scene playing, just before the next frame.
    let mut alone = Sandbox::new(gl.clone(), SIZE, 48_000);
    start(&mut alone)?;
    assert!(alone.set_control("hits", &[]), "the press is taken");
    let wanted = finish(&mut alone);

    // Pressed while the page waits for the context, or while it compiles
    // the scene again (the script worker loading): the press waits.
    for when in ["lost", "rebuilding"] {
        let mut lost = Sandbox::new(gl.clone(), SIZE, 48_000);
        start(&mut lost)?;
        lost.lose();
        if when == "rebuilding" {
            lost.rebind(gl.clone());
        }
        assert!(lost.set_control("hits", &[]), "{when}: the press is taken");
        if when == "lost" {
            lost.rebind(gl.clone());
        }
        lost.load("state", files(&pairs), no_assets, Vec::new())
            .map_err(|e| anyhow!(e))?;
        let restored = finish(&mut lost);
        assert_eq!(restored.0, wanted.0, "{when}: the count includes the press");
        assert!(restored.1 == wanted.1, "{when}: the same picture");
    }
    Ok(())
}

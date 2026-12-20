// ============================================================================
// Module:       compositor (integration test)
// Description:  The transition compositor against a real GLSL compiler:
//               crossfade and fade-through-black at known progress, a
//               custom transition, the compile counter, and a resize that
//               keeps a feedback scene's contents.
//
// Dependencies: anyhow; strobe-gfx (headless context, player, compositor)
// ============================================================================

//! Compositor tests.
//!
//! Two solid-colour scenes stand in for the outgoing and incoming cues, so
//! the expected mix is arithmetic. Like `render.rs`, each test opens a
//! headless EGL context (Mesa llvmpipe on CI) and reports a skip when none
//! exists, unless `STROBE_REQUIRE_HEADLESS_GL` is set.

use anyhow::{Result, anyhow};
use std::path::PathBuf;
use strobe_gfx::{
    Api, Blend, Caps, Compositor, FrameInputs, Headless, Mouse, Options, ScenePlayer,
};
use strobe_scene::SceneFolder;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::ControlBank;
use strobe_scene::scene::SceneDef;

/// The target the tests render at.
const SIZE: [i32; 2] = [32, 18];

const BOTH: [Api; 2] = [Api::DesktopCore33, Api::Gles30];

fn context(api: Api) -> Result<Option<Headless>> {
    match Headless::new(api) {
        Ok(headless) => Ok(Some(headless)),
        Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
            strobe_gfx::skip::note(format_args!("no headless {api:?} context ({error})"));
            Ok(None)
        }
        Err(error) => Err(anyhow!("headless {api:?} context required: {error}")),
    }
}

fn folder(json: &str, shader: &str) -> Result<SceneFolder> {
    Ok(SceneFolder {
        dir: PathBuf::from("."),
        def: SceneDef::parse(json, "test")?,
        shader: shader.to_string(),
        pass_shaders: Vec::new(),
        script: None,
    })
}

/// Renders `frames` frames of `player`.
fn render(player: &mut ScenePlayer, scene: &SceneFolder, frames: u64) -> Result<()> {
    let controls = ControlBank::new(scene.def.controls.clone())?;
    let audio = vec![0.0; SCALARS.len()];
    for frame in 0..frames {
        player.render(&FrameInputs {
            time: frame as f32 / 60.0,
            frame,
            mouse: Mouse::default(),
            audio: &audio,
            controls: &controls,
            transitions: &[],
        });
    }
    Ok(())
}

/// The pixel at (`x`, `y`) of an RGBA8 frame read back top row first.
fn pixel(pixels: &[u8], size: [i32; 2], x: i32, y: i32) -> Result<[u8; 4]> {
    let offset = ((y * size[0] + x) * 4) as usize;
    let px = pixels
        .get(offset..offset + 4)
        .ok_or_else(|| anyhow!("readback too short"))?;
    Ok([px[0], px[1], px[2], px[3]])
}

fn near(actual: u8, expected: u8) -> bool {
    actual.abs_diff(expected) <= 2
}

const RED: &str = "vec4 renderMain() { return vec4(1.0, 0.0, 0.0, 1.0); }";
const BLUE: &str = "vec4 renderMain() { return vec4(0.0, 0.0, 1.0, 1.0); }";

#[test]
fn a_crossfade_gives_the_outgoing_frame_the_mix_and_the_incoming_frame() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let (red, blue) = (folder("{}", RED)?, folder("{}", BLUE)?);
        let mut a = ScenePlayer::new(gl, &caps, &red, SIZE, Options::default())?;
        let mut b = ScenePlayer::new(gl, &caps, &blue, SIZE, Options::default())?;
        render(&mut a, &red, 1)?;
        render(&mut b, &blue, 1)?;
        let compositor = Compositor::new(gl, &caps, SIZE)?;

        for (progress, expected) in [(0.0, [255, 0, 0]), (0.5, [128, 0, 128]), (1.0, [0, 0, 255])] {
            compositor.render(
                a.output_texture(),
                b.output_texture(),
                Blend::Crossfade,
                progress,
            );
            let px = pixel(&compositor.read_output(), SIZE, 16, 9)?;
            assert!(
                near(px[0], expected[0]) && near(px[1], expected[1]) && near(px[2], expected[2]),
                "{api:?} progress {progress}: expected {expected:?}, got {px:?}"
            );
        }
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

#[test]
fn a_kept_mix_is_a_copy_of_the_last_frame_that_a_later_fade_can_leave() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let (red, blue) = (folder("{}", RED)?, folder("{}", BLUE)?);
        let mut a = ScenePlayer::new(gl, &caps, &red, SIZE, Options::default())?;
        let mut b = ScenePlayer::new(gl, &caps, &blue, SIZE, Options::default())?;
        render(&mut a, &red, 1)?;
        render(&mut b, &blue, 1)?;
        let mut compositor = Compositor::new(gl, &caps, SIZE)?;
        assert!(compositor.kept_mix().is_none(), "{api:?}: nothing kept yet");

        // Half way from red to blue, kept; then the target moves on.
        compositor.render(
            a.output_texture(),
            b.output_texture(),
            Blend::Crossfade,
            0.5,
        );
        compositor.keep_mix()?;
        compositor.render(
            a.output_texture(),
            b.output_texture(),
            Blend::Crossfade,
            1.0,
        );
        let kept = compositor
            .kept_mix()
            .ok_or_else(|| anyhow!("{api:?}: no kept mix"))?;
        // A new fade that leaves the kept picture: at its start the frame
        // is the kept mix, not red or blue.
        compositor.render(kept, b.output_texture(), Blend::Crossfade, 0.0);
        let px = pixel(&compositor.read_output(), SIZE, 16, 9)?;
        assert!(
            near(px[0], 128) && near(px[1], 0) && near(px[2], 128),
            "{api:?}: the fade starts from the kept mix, got {px:?}"
        );
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

#[test]
fn a_fade_through_black_goes_dark_in_the_middle() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let (red, blue) = (folder("{}", RED)?, folder("{}", BLUE)?);
        let mut a = ScenePlayer::new(gl, &caps, &red, SIZE, Options::default())?;
        let mut b = ScenePlayer::new(gl, &caps, &blue, SIZE, Options::default())?;
        render(&mut a, &red, 1)?;
        render(&mut b, &blue, 1)?;
        let compositor = Compositor::new(gl, &caps, SIZE)?;

        for (progress, expected) in [
            (0.0, [255, 0, 0]),
            (0.25, [128, 0, 0]),
            (0.5, [0, 0, 0]),
            (0.75, [0, 0, 128]),
            (1.0, [0, 0, 255]),
        ] {
            compositor.render(
                a.output_texture(),
                b.output_texture(),
                Blend::FadeThroughBlack,
                progress,
            );
            let px = pixel(&compositor.read_output(), SIZE, 16, 9)?;
            assert!(
                near(px[0], expected[0]) && near(px[1], expected[1]) && near(px[2], expected[2]),
                "{api:?} progress {progress}: expected {expected:?}, got {px:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_progress_that_is_not_a_number_reaches_a_custom_transition_as_zero() -> Result<()> {
    // `uv.x >= progress` is true everywhere at progress 0 and false
    // everywhere at NaN, so the outgoing (red) frame shows only when the
    // uniform was cleaned the way `weights` cleans it.
    const GATE: &str = "vec4 transition(vec2 uv) {\n\
        return uv.x >= progress ? getFromColor(uv) : getToColor(uv);\n\
    }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let (red, blue) = (folder("{}", RED)?, folder("{}", BLUE)?);
        let mut a = ScenePlayer::new(gl, &caps, &red, SIZE, Options::default())?;
        let mut b = ScenePlayer::new(gl, &caps, &blue, SIZE, Options::default())?;
        render(&mut a, &red, 1)?;
        render(&mut b, &blue, 1)?;
        let mut compositor = Compositor::new(gl, &caps, SIZE)?;
        let gate = compositor.add_custom(GATE)?;
        for progress in [f32::NAN, f32::NEG_INFINITY, -3.0] {
            compositor.render(
                a.output_texture(),
                b.output_texture(),
                Blend::Custom(gate),
                progress,
            );
            let px = pixel(&compositor.read_output(), SIZE, 16, 9)?;
            assert!(
                near(px[0], 255) && near(px[2], 0),
                "{api:?}: progress {progress} should read as 0 and show the outgoing frame, got {px:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_custom_transition_is_compiled_once_and_mixes_by_its_own_rule() -> Result<()> {
    // A wipe: the incoming scene is revealed from the left as progress grows.
    const WIPE: &str = "vec4 transition(vec2 uv) {\n\
        return uv.x < progress ? getToColor(uv) : getFromColor(uv);\n\
    }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let (red, blue) = (folder("{}", RED)?, folder("{}", BLUE)?);
        let mut a = ScenePlayer::new(gl, &caps, &red, SIZE, Options::default())?;
        let mut b = ScenePlayer::new(gl, &caps, &blue, SIZE, Options::default())?;
        render(&mut a, &red, 1)?;
        render(&mut b, &blue, 1)?;
        let mut compositor = Compositor::new(gl, &caps, SIZE)?;
        let wipe = compositor.add_custom(WIPE)?;

        let before = gl.shader_compiles();
        let queries = gl.state_queries();
        compositor.render(
            a.output_texture(),
            b.output_texture(),
            Blend::Custom(wipe),
            0.5,
        );
        assert_eq!(
            gl.state_queries(),
            queries,
            "{api:?}: rendering a transition must not query the driver (D497)"
        );
        let pixels = compositor.read_output();
        let left = pixel(&pixels, SIZE, 4, 9)?;
        let right = pixel(&pixels, SIZE, 28, 9)?;
        assert!(
            near(left[2], 255) && near(left[0], 0),
            "{api:?}: the left of the wipe shows the incoming scene, got {left:?}"
        );
        assert!(
            near(right[0], 255) && near(right[2], 0),
            "{api:?}: the right of the wipe still shows the outgoing scene, got {right:?}"
        );
        assert_eq!(
            gl.shader_compiles(),
            before,
            "{api:?}: rendering a transition must not compile a shader"
        );
    }
    Ok(())
}

#[test]
fn a_custom_transition_linked_on_the_worker_mixes_the_same_and_links_nothing_here() -> Result<()> {
    const WIPE: &str = "vec4 transition(vec2 uv) {\n\
        return uv.x < progress ? getToColor(uv) : getFromColor(uv);\n\
    }";
    for api in BOTH {
        let Some(mut headless) = context(api)? else {
            continue;
        };
        headless.gl_mut().force_blocking_compile();
        match headless.open_link_worker() {
            Ok(worker) => headless.gl().attach_link_worker(worker),
            Err(error) if std::env::var_os("STROBE_REQUIRE_HEADLESS_GL").is_none() => {
                strobe_gfx::skip::note(format_args!("no {api:?} link worker ({error})"));
                continue;
            }
            Err(error) => return Err(anyhow!("{api:?} link worker required: {error}")),
        }
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let (red, blue) = (folder("{}", RED)?, folder("{}", BLUE)?);
        let mut a = ScenePlayer::new(gl, &caps, &red, SIZE, Options::default())?;
        let mut b = ScenePlayer::new(gl, &caps, &blue, SIZE, Options::default())?;
        render(&mut a, &red, 1)?;
        render(&mut b, &blue, 1)?;
        let mut compositor = Compositor::new(gl, &caps, SIZE)?;
        let links = gl.program_links();
        let pending = compositor
            .start_custom(WIPE)
            .ok_or_else(|| anyhow!("{api:?}: the worker should take the transition"))?;
        let began = std::time::Instant::now();
        while !pending.ready() {
            anyhow::ensure!(
                began.elapsed() < std::time::Duration::from_secs(60),
                "the worker never finished the transition"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let wipe = compositor.finish_custom(pending)?;
        assert_eq!(
            gl.program_links(),
            links,
            "{api:?}: the frame thread linked nothing"
        );
        compositor.render(
            a.output_texture(),
            b.output_texture(),
            Blend::Custom(wipe),
            0.5,
        );
        let pixels = compositor.read_output();
        let left = pixel(&pixels, SIZE, 4, 9)?;
        let right = pixel(&pixels, SIZE, 28, 9)?;
        assert!(
            near(left[2], 255) && near(right[0], 255),
            "{api:?}: the wipe from the worker shows incoming left and outgoing right, got {left:?} {right:?}"
        );
    }
    Ok(())
}

#[test]
fn a_broken_custom_transition_is_an_error_not_a_panic() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut compositor = Compositor::new(gl, &caps, SIZE)?;
        let error = compositor
            .add_custom("vec4 transition(vec2 uv) { return nonsense; }")
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(
            error.contains("transition shader") && error.contains("nonsense"),
            "{api:?}: the error should carry the driver's log: {error}"
        );
        // A handle that was never made falls back to a crossfade.
        let (red, blue) = (folder("{}", RED)?, folder("{}", BLUE)?);
        let mut a = ScenePlayer::new(gl, &caps, &red, SIZE, Options::default())?;
        let mut b = ScenePlayer::new(gl, &caps, &blue, SIZE, Options::default())?;
        render(&mut a, &red, 1)?;
        render(&mut b, &blue, 1)?;
        compositor.render(
            a.output_texture(),
            b.output_texture(),
            Blend::Custom(7),
            0.5,
        );
        let px = pixel(&compositor.read_output(), SIZE, 16, 9)?;
        assert!(
            near(px[0], 128) && near(px[2], 128),
            "{api:?}: an unknown handle should crossfade, got {px:?}"
        );
    }
    Ok(())
}

#[test]
fn compositing_does_not_compile_and_the_counter_counts_compiles() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let start = gl.shader_compiles();
    let red = folder("{}", RED)?;
    let mut a = ScenePlayer::new(gl, &caps, &red, SIZE, Options::default())?;
    // One pass: a vertex shader and a fragment shader.
    assert_eq!(
        gl.shader_compiles() - start,
        2,
        "a one-pass scene compiles two shader stages"
    );
    let compositor = Compositor::new(gl, &caps, SIZE)?;
    let loaded = gl.shader_compiles();
    render(&mut a, &red, 1)?;
    for step in 0..100 {
        compositor.render(
            a.output_texture(),
            a.output_texture(),
            Blend::Crossfade,
            step as f32 / 100.0,
        );
    }
    assert_eq!(
        gl.shader_compiles(),
        loaded,
        "a hundred transition frames compiled something"
    );
    Ok(())
}

#[test]
fn resizing_while_keeping_carries_a_feedback_scene_over_and_resizing_does_not() -> Result<()> {
    // Each frame adds 0.1 to the accumulator: after four frames it holds 0.4.
    let json = r#"{ "PASSES": [ {"TARGET": "acc", "DOUBLE_BUFFER": true} ] }"#;
    let shader = r#"
        vec4 renderMain() {
            if (PASSINDEX == 0) { return texture(acc, _uv) + vec4(0.1, 0.0, 0.0, 0.0); }
            return vec4(texture(acc, _uv).rgb, 1.0);
        }"#;
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let big = [32, 18];
        let small = [16, 9];

        // Warm up small, then grow keeping the contents, and draw one more
        // frame: the accumulator continues from 0.4 to 0.5.
        let mut kept = ScenePlayer::new(gl, &caps, &scene, small, Options::default())?;
        render(&mut kept, &scene, 4)?;
        kept.resize_keeping(big)?;
        render(&mut kept, &scene, 1)?;
        let px = pixel(&kept.read_output(), big, 16, 9)?;
        assert!(
            near(px[0], 128),
            "{api:?}: a kept resize should continue from the warm-up (0.5), got {px:?}"
        );

        // A plain resize restarts from black: one frame gives 0.1.
        let mut restarted = ScenePlayer::new(gl, &caps, &scene, small, Options::default())?;
        render(&mut restarted, &scene, 4)?;
        restarted.resize(big)?;
        render(&mut restarted, &scene, 1)?;
        let px = pixel(&restarted.read_output(), big, 16, 9)?;
        assert!(
            near(px[0], 26),
            "{api:?}: a plain resize restarts from black (0.1), got {px:?}"
        );
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

#[test]
fn a_staged_scene_mixes_at_half_before_and_after_it_takes_the_live_size() -> Result<()> {
    // The second live slot (U-32): the staged scene is a small picture until
    // the fader leaves 0, is resized to the live size to be mixed, and is
    // put back when the fader returns. The mix is the same at both sizes
    // and the scene renders at each.
    const SMALL: [i32; 2] = [16, 9];
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let (red, blue) = (folder("{}", RED)?, folder("{}", BLUE)?);
        let mut live = ScenePlayer::new(gl, &caps, &red, SIZE, Options::default())?;
        let mut staged = ScenePlayer::new(gl, &caps, &blue, SMALL, Options::default())?;
        render(&mut live, &red, 1)?;
        render(&mut staged, &blue, 1)?;
        let compositor = Compositor::new(gl, &caps, SIZE)?;

        compositor.render(
            live.output_texture(),
            staged.output_texture(),
            Blend::Crossfade,
            0.5,
        );
        let small = pixel(&compositor.read_output(), SIZE, 16, 9)?;
        assert!(
            near(small[0], 128) && near(small[1], 0) && near(small[2], 128),
            "{api:?}: half way with the staged scene still small: {small:?}"
        );

        staged.resize(SIZE)?;
        render(&mut staged, &blue, 1)?;
        assert_eq!(staged.render_size(), SIZE, "{api:?}: it took the live size");
        compositor.render(
            live.output_texture(),
            staged.output_texture(),
            Blend::Crossfade,
            0.5,
        );
        let full = pixel(&compositor.read_output(), SIZE, 16, 9)?;
        assert!(
            near(full[0], 128) && near(full[1], 0) && near(full[2], 128),
            "{api:?}: half way at the live size: {full:?}"
        );

        staged.resize(SMALL)?;
        render(&mut staged, &blue, 1)?;
        let back = pixel(&staged.read_output(), SMALL, 8, 4)?;
        assert!(
            near(back[2], 255) && near(back[0], 0),
            "{api:?}: it still renders after shrinking back: {back:?}"
        );
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

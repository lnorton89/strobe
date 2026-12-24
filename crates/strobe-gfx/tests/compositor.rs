// ============================================================================
// Module:       compositor (integration test)
// Description:  The transition compositor against a real GLSL compiler:
//               crossfade and fade-through-black at known progress, a
//               custom transition, the staged deck's layers, the compile
//               counter, and a resize that keeps a feedback scene's
//               contents.
//
// Dependencies: anyhow; strobe-gfx (headless context, player, compositor, post);
//               strobe-scene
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
    Api, Blend, Caps, Compositor, FrameInputs, Headless, Layer, Mouse, Options, Post, ScenePlayer,
    weights,
};
use strobe_scene::SceneFolder;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::ControlBank;
use strobe_scene::meta::MetaValues;
use strobe_scene::palette::Ramp;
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

const LAYERS: [Layer; 4] = [Layer::Screen, Layer::Add, Layer::Multiply, Layer::Mask];

/// What `amount` of `layer` gives for a live and a staged channel value,
/// `light` being the staged colour's luminance: the textbook blend, mixed in
/// by the amount (added by it, for Add).
fn laid(layer: Layer, live: f32, staged: f32, light: f32, amount: f32) -> f32 {
    let full = match layer {
        Layer::Screen => 1.0 - (1.0 - live) * (1.0 - staged),
        Layer::Add => return (live + staged * amount).min(1.0),
        Layer::Multiply => live * staged,
        Layer::Mask => live * light,
    };
    live + (full - live) * amount
}

#[test]
fn each_layer_lays_the_staged_scene_over_the_live_one_by_its_own_rule() -> Result<()> {
    // D1325. Two flat colours with no channel at an end, one of them bright
    // enough that Add clips.
    const LIVE: [f32; 3] = [0.8, 0.4, 0.2];
    const STAGED: [f32; 3] = [0.5, 0.25, 1.0];
    let light = 0.2126 * STAGED[0] + 0.7152 * STAGED[1] + 0.0722 * STAGED[2];
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let live = folder(
            "{}",
            "vec4 renderMain() { return vec4(0.8, 0.4, 0.2, 1.0); }",
        )?;
        let staged = folder(
            "{}",
            "vec4 renderMain() { return vec4(0.5, 0.25, 1.0, 1.0); }",
        )?;
        let mut a = ScenePlayer::new(gl, &caps, &live, SIZE, Options::default())?;
        let mut b = ScenePlayer::new(gl, &caps, &staged, SIZE, Options::default())?;
        render(&mut a, &live, 1)?;
        render(&mut b, &staged, 1)?;
        let mut compositor = Compositor::new(gl, &caps, SIZE)?;
        compositor.prepare_layers()?;
        for layer in LAYERS {
            for amount in [0.0, 0.5, 1.0] {
                // No Take, one half way, and one that is done.
                for take in [0.0, 0.5, 1.0] {
                    compositor.render_layer(
                        a.output_texture(),
                        b.output_texture(),
                        layer,
                        amount,
                        weights(Blend::Crossfade, take),
                    );
                    let px = pixel(&compositor.read_output(), SIZE, 16, 9)?;
                    for channel in 0..3 {
                        let over = laid(layer, LIVE[channel], STAGED[channel], light, amount);
                        let expected = over + (STAGED[channel] - over) * take;
                        assert!(
                            near(px[channel], (expected * 255.0).round() as u8),
                            "{api:?} {layer:?} amount {amount} take {take} channel {channel}: \
                             expected {:.1}, got {px:?}",
                            expected * 255.0
                        );
                    }
                }
            }
        }
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

#[test]
fn a_palette_colours_what_a_layer_made_and_not_the_live_scene_alone() -> Result<()> {
    // The palette (D1271) is on the finished frame, after the deck (D1325).
    // One red: white comes out red and black stays black, so each pair here
    // gives the opposite of what the live scene alone would.
    const BLACK: &str = "vec4 renderMain() { return vec4(0.0, 0.0, 0.0, 1.0); }";
    const WHITE: &str = "vec4 renderMain() { return vec4(1.0); }";
    let mut values = MetaValues::default().with_palette(Ramp::new(&[[255, 0, 0]]));
    values.palette_amount = 1.0;
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let (black, white) = (folder("{}", BLACK)?, folder("{}", WHITE)?);
        let mut dark = ScenePlayer::new(gl, &caps, &black, SIZE, Options::default())?;
        let mut light = ScenePlayer::new(gl, &caps, &white, SIZE, Options::default())?;
        render(&mut dark, &black, 1)?;
        render(&mut light, &white, 1)?;
        let mut compositor = Compositor::new(gl, &caps, SIZE)?;
        compositor.prepare_layers()?;
        let mut post = Post::new(gl, &caps, SIZE)?;
        for layer in LAYERS {
            let lightens = match layer {
                Layer::Screen | Layer::Add => true,
                Layer::Multiply | Layer::Mask => false,
            };
            let (live, staged) = if lightens {
                (&dark, &light)
            } else {
                (&light, &dark)
            };
            compositor.render_layer(
                live.output_texture(),
                staged.output_texture(),
                layer,
                1.0,
                [1.0, 0.0],
            );
            assert!(
                post.apply(compositor.output_texture(), &values)?,
                "{api:?} {layer:?}: the palette is drawn"
            );
            let px = pixel(&post.read_output(), SIZE, 16, 9)?;
            let expected = [if lightens { 255 } else { 0 }, 0, 0];
            assert!(
                (0..3).all(|channel| near(px[channel], expected[channel])),
                "{api:?} {layer:?}: expected {expected:?}, got {px:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_layer_at_zero_is_the_live_picture_to_the_byte() -> Result<()> {
    const RAMP: &str = "vec4 renderMain() { return vec4(_uv.x, _uv.y, _uv.x * _uv.y, 1.0); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let (ramp, blue) = (folder("{}", RAMP)?, folder("{}", BLUE)?);
        let mut a = ScenePlayer::new(gl, &caps, &ramp, SIZE, Options::default())?;
        let mut b = ScenePlayer::new(gl, &caps, &blue, SIZE, Options::default())?;
        render(&mut a, &ramp, 1)?;
        render(&mut b, &blue, 1)?;
        let live = a.read_output();
        let mut compositor = Compositor::new(gl, &caps, SIZE)?;
        compositor.prepare_layers()?;
        for layer in LAYERS {
            for amount in [0.0, f32::NAN] {
                compositor.render_layer(
                    a.output_texture(),
                    b.output_texture(),
                    layer,
                    amount,
                    [1.0, 0.0],
                );
                assert!(
                    compositor.read_output() == live,
                    "{api:?} {layer:?} at {amount} changed the live picture"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn changing_the_layer_or_its_amount_compiles_nothing_and_asks_the_driver_nothing() -> Result<()> {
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

        // Never prepared, it is a crossfade rather than a black output.
        compositor.render_layer(
            a.output_texture(),
            b.output_texture(),
            Layer::Multiply,
            0.5,
            [1.0, 0.0],
        );
        let px = pixel(&compositor.read_output(), SIZE, 16, 9)?;
        assert!(
            near(px[0], 128) && near(px[2], 128),
            "{api:?}: without its program a layer crossfades, got {px:?}"
        );

        compositor.prepare_layers()?;
        let (compiles, queries) = (gl.shader_compiles(), gl.state_queries());
        for step in 0..100 {
            compositor.prepare_layers()?;
            compositor.render_layer(
                a.output_texture(),
                b.output_texture(),
                LAYERS[step % LAYERS.len()],
                step as f32 / 100.0,
                [1.0, 0.0],
            );
        }
        assert_eq!(gl.shader_compiles(), compiles, "{api:?}: compiled");
        assert_eq!(gl.state_queries(), queries, "{api:?}: queried (D497)");
    }
    Ok(())
}

#[test]
fn a_custom_transition_nobody_wants_any_more_gives_its_place_to_the_next() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut compositor = Compositor::new(gl, &caps, SIZE)?;
        let source = |n: usize| {
            format!("vec4 transition(vec2 uv) {{ return getToColor(uv) * {n}.0 / {n}.0; }}")
        };
        // Nobody leases this one: it stays.
        let kept = compositor.add_custom(&source(1))?;
        let mut lease = None;
        for night in 2..8 {
            let handle = compositor.add_custom(&source(night))?;
            assert_ne!(handle, kept, "{api:?}: the unleased one is not replaced");
            // The playlist before it is closed when this one takes over.
            lease = compositor.lease(handle);
            assert!(lease.is_some(), "{api:?}: a new transition can be leased");
        }
        assert!(
            compositor.custom_count() <= 3,
            "{api:?}: six playlists leave {} transitions",
            compositor.custom_count()
        );
        drop(lease);
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

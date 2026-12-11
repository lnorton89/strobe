// ============================================================================
// Module:       vr (integration test)
// Description:  Draws an eye's view of a picture on VR's curved screen on
//               headless GL, in both dialects, and checks which texel each
//               part of the view sees.
//
// Dependencies: anyhow; strobe-gfx (headless context, vr)
// ============================================================================

//! The VR eye program against a real GLSL compiler (D760).
//!
//! `strobe_gfx::vr`'s unit tests prove the geometry on the CPU; this proves
//! the shader does the same sums. Like `render.rs`, it skips where no
//! headless EGL exists unless `STROBE_REQUIRE_HEADLESS_GL` is set.

use anyhow::{Result, anyhow};
use strobe_gfx::gl::{Format, Sampling};
use strobe_gfx::vr::{Eye, Placement, Shape, Surround};
use strobe_gfx::{Api, Caps, Headless};

/// A headless context, or `None` (after saying so) when none exists here.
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

const VIEW: i32 = 32;

/// The view straight ahead from the origin, 90° wide and high, of a 2:1
/// picture whose left half is red and right half blue, on the default
/// screen; `black` blacks it out. `None` where there is no context.
fn view(api: Api, black: bool) -> Result<Option<Vec<u8>>> {
    let Some(headless) = context(api)? else {
        return Ok(None);
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let red_blue = [255, 0, 0, 255, 0, 0, 255, 255];
    let picture = gl
        .texture_2d(2, 1, Format::Rgba8, Sampling::LINEAR_CLAMP, Some(&red_blue))
        .map_err(|e| anyhow!(e))?;
    let target = gl
        .texture_2d(VIEW, VIEW, Format::Rgba8, Sampling::LINEAR_CLAMP, None)
        .map_err(|e| anyhow!(e))?;
    let fbo = gl.framebuffer(&target).map_err(|e| anyhow!(e))?;
    let surround = Surround::new(gl, &caps).map_err(|e| anyhow!(e))?;
    let eye = Eye {
        position: [0.0; 3],
        orientation: [0.0, 0.0, 0.0, 1.0],
        tangents: [-1.0, 1.0, -1.0, 1.0],
    };
    gl.bind_framebuffer(Some(&fbo));
    surround.draw(
        &picture,
        &eye,
        [VIEW, VIEW],
        &Placement::of(Shape::Screen),
        black,
        None,
    );
    gl.bind_framebuffer(None);
    if let Some(code) = gl.error() {
        return Err(anyhow!("GL error 0x{code:x}"));
    }
    Ok(Some(gl.read_rgba8(&fbo, VIEW, VIEW)))
}

/// The pixel at `[x, y]` of a bottom-up readback.
fn pixel(pixels: &[u8], [x, y]: [i32; 2]) -> Result<[u8; 4]> {
    let at = usize::try_from((y * VIEW + x) * 4)?;
    let px = pixels
        .get(at..at + 4)
        .ok_or_else(|| anyhow!("readback too short"))?;
    Ok([px[0], px[1], px[2], px[3]])
}

#[test]
fn the_screen_shows_the_pictures_halves_where_they_hang_and_black_around() -> Result<()> {
    for api in [Api::DesktopCore33, Api::Gles30] {
        let Some(pixels) = view(api, false)? else {
            continue;
        };
        let middle = VIEW / 2;
        // A quarter in from the left looks 26.6° left: u = 0.2, the red half.
        let left = pixel(&pixels, [VIEW / 4, middle])?;
        let right = pixel(&pixels, [3 * VIEW / 4, middle])?;
        let above = pixel(&pixels, [middle, VIEW - 1])?;
        assert!(
            left[0] > 200 && left[2] < 40,
            "{api:?}: left is red: {left:?}"
        );
        assert!(
            right[2] > 200 && right[0] < 40,
            "{api:?}: right is blue: {right:?}"
        );
        assert_eq!(
            above,
            [0, 0, 0, 255],
            "{api:?}: 45° up is above the screen, so black"
        );
    }
    Ok(())
}

#[test]
fn a_blacked_out_eye_sees_only_black() -> Result<()> {
    for api in [Api::DesktopCore33, Api::Gles30] {
        let Some(pixels) = view(api, true)? else {
            continue;
        };
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|px| *px == [0, 0, 0, 255]),
            "{api:?}: every pixel black"
        );
    }
    Ok(())
}

/// A scene that shows whether a headset draws it (red) and where its
/// middle pixel's ray points across (green, 0.5 straight ahead).
const RAY_SCENE: &str = "vec4 renderMain() {\n\
    \x20   return vec4(strobe_VrActive() ? 1.0 : 0.0, strobe_VrDir().x * 0.5 + 0.5, 0.0, 1.0);\n\
    }\n";

/// The middle pixel of [`RAY_SCENE`] drawn for `view`.
fn ray_scene_middle(api: Api, view: Option<Eye>) -> Result<Option<[u8; 4]>> {
    let Some(headless) = context(api)? else {
        return Ok(None);
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let scene = strobe_scene::SceneFolder {
        dir: std::path::PathBuf::from("."),
        def: strobe_scene::scene::SceneDef::parse("{}", "test")?,
        shader: RAY_SCENE.to_string(),
        pass_shaders: Vec::new(),
        script: None,
    };
    let controls = strobe_scene::control::ControlBank::new(scene.def.controls.clone())?;
    let audio = vec![0.0; strobe_scene::audio::SCALARS.len()];
    let mut player = strobe_gfx::ScenePlayer::new(
        gl,
        &caps,
        &scene,
        [VIEW, VIEW],
        strobe_gfx::Options::default(),
    )?;
    player.set_view(view);
    player.render(&strobe_gfx::FrameInputs {
        time: 0.0,
        frame: 0,
        mouse: strobe_gfx::Mouse::default(),
        audio: &audio,
        controls: &controls,
        transitions: &[],
    });
    if let Some(code) = gl.error() {
        return Err(anyhow!("GL error 0x{code:x}"));
    }
    pixel(&player.read_output(), [VIEW / 2, VIEW / 2]).map(Some)
}

#[test]
fn a_scene_sees_the_screen_camera_until_a_headset_eye_is_set() -> Result<()> {
    for api in [Api::DesktopCore33, Api::Gles30] {
        let Some(screen) = ray_scene_middle(api, None)? else {
            continue;
        };
        assert!(
            screen[0] == 0 && screen[1].abs_diff(128) <= 6,
            "{api:?}: no headset, the forward camera looks ahead: {screen:?}"
        );
        // An eye turned a quarter left: its middle ray is -x.
        let half = std::f32::consts::FRAC_PI_4;
        let left = Eye {
            position: [0.0; 3],
            orientation: [0.0, half.sin(), 0.0, half.cos()],
            tangents: [-1.0, 1.0, -1.0, 1.0],
        };
        let Some(eye) = ray_scene_middle(api, Some(left))? else {
            continue;
        };
        assert!(
            eye[0] == 255 && eye[1] <= 6,
            "{api:?}: a headset eye, looking left: {eye:?}"
        );
    }
    Ok(())
}

#[test]
fn a_label_hangs_where_it_is_placed_over_a_blacked_out_eye() -> Result<()> {
    for api in [Api::DesktopCore33, Api::Gles30] {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let picture = gl
            .texture_2d(
                1,
                1,
                Format::Rgba8,
                Sampling::LINEAR_CLAMP,
                Some(&[0, 0, 255, 255]),
            )
            .map_err(|e| anyhow!(e))?;
        let red = gl
            .texture_2d(
                1,
                1,
                Format::Rgba8,
                Sampling::LINEAR_CLAMP,
                Some(&[255, 0, 0, 255]),
            )
            .map_err(|e| anyhow!(e))?;
        let target = gl
            .texture_2d(VIEW, VIEW, Format::Rgba8, Sampling::LINEAR_CLAMP, None)
            .map_err(|e| anyhow!(e))?;
        let fbo = gl.framebuffer(&target).map_err(|e| anyhow!(e))?;
        let surround = Surround::new(gl, &caps).map_err(|e| anyhow!(e))?;
        let eye = Eye {
            position: [0.0; 3],
            orientation: [0.0, 0.0, 0.0, 1.0],
            tangents: [-1.0, 1.0, -1.0, 1.0],
        };
        // A 0.6 m square 1 m ahead: it covers the middle 30% of a 90° view.
        let label = strobe_gfx::vr::Overlay {
            texture: &red,
            centre: [0.0, 0.0, -1.0],
            right: [0.3, 0.0, 0.0],
            up: [0.0, 0.3, 0.0],
            alpha: 1.0,
        };
        gl.bind_framebuffer(Some(&fbo));
        surround.draw(
            &picture,
            &eye,
            [VIEW, VIEW],
            &Placement::of(Shape::Screen),
            true,
            Some(&label),
        );
        gl.bind_framebuffer(None);
        let pixels = gl.read_rgba8(&fbo, VIEW, VIEW);
        let middle = pixel(&pixels, [VIEW / 2, VIEW / 2])?;
        let corner = pixel(&pixels, [1, 1])?;
        assert_eq!(middle, [255, 0, 0, 255], "{api:?}: the label in the middle");
        assert_eq!(corner, [0, 0, 0, 255], "{api:?}: blacked out around it");
    }
    Ok(())
}

#[test]
fn eyes_begun_together_poll_ready_and_finish_into_working_players() -> Result<()> {
    for api in [Api::DesktopCore33, Api::Gles30] {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = strobe_scene::SceneFolder {
            dir: std::path::PathBuf::from("."),
            def: strobe_scene::scene::SceneDef::parse("{}", "test")?,
            shader: RAY_SCENE.to_string(),
            pass_shaders: Vec::new(),
            script: None,
        };
        let controls = strobe_scene::control::ControlBank::new(scene.def.controls.clone())?;
        let audio = vec![0.0; strobe_scene::audio::SCALARS.len()];
        // Both eyes are with the driver before either is read.
        let mut pending = Vec::new();
        for _ in 0..2 {
            pending.push(strobe_gfx::ScenePlayer::begin(
                gl,
                &caps,
                &scene,
                [VIEW, VIEW],
                strobe_gfx::Options::default(),
                &[],
            )?);
        }
        let started = std::time::Instant::now();
        while !pending.iter().all(|eye| eye.ready(gl)) {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(30),
                "{api:?}: the eyes never finished compiling"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let half = std::f32::consts::FRAC_PI_4;
        let looks = [
            None,
            Some(Eye {
                position: [0.0; 3],
                orientation: [0.0, half.sin(), 0.0, half.cos()],
                tangents: [-1.0, 1.0, -1.0, 1.0],
            }),
        ];
        let mut middles = Vec::new();
        for (eye, view) in pending.into_iter().zip(looks) {
            let mut player = eye.finish(gl, &caps)?;
            player.set_view(view);
            player.render(&strobe_gfx::FrameInputs {
                time: 0.0,
                frame: 0,
                mouse: strobe_gfx::Mouse::default(),
                audio: &audio,
                controls: &controls,
                transitions: &[],
            });
            middles.push(pixel(&player.read_output(), [VIEW / 2, VIEW / 2])?);
        }
        assert!(
            middles[0][0] == 0 && middles[1][0] == 255,
            "{api:?}: each finished eye draws its own view: {middles:?}"
        );
    }
    Ok(())
}

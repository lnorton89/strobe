// ============================================================================
// Module:       render (integration test)
// Description:  Compiles and renders scenes on headless GL in both dialects:
//               desktop 3.3 core (native path) and GLES 3.0 (ANGLE path).
//
// Dependencies: anyhow; strobe-gfx (headless context, player), strobe-scene
// ============================================================================

//! Renderer tests against a real GLSL compiler.
//!
//! Each test opens a headless EGL context — Mesa's llvmpipe on a Linux CI
//! runner, no GPU and no display needed — and asserts on pixels read back
//! from the scene's output. Where no headless EGL exists (a Windows
//! runner), the tests report a skip and pass, unless
//! `STROBE_REQUIRE_HEADLESS_GL` is set, which CI's Linux job does so a
//! missing driver cannot pass silently there.

use anyhow::{Result, anyhow};
use std::path::PathBuf;
use std::time::Duration;
use strobe_gfx::gl::trace::Event;
use strobe_gfx::gl::{Bindings, prime};
use strobe_gfx::slices::{Budget, Cost, Pacer, SliceTimer};
use strobe_gfx::{
    Api, AudioTextures, Caps, FrameInputs, GpuTimer, Headless, Mouse, Options, ScenePlayer,
};
use strobe_scene::SceneFolder;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::ControlBank;
use strobe_scene::scene::SceneDef;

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

fn folder(json: &str, shader: &str) -> Result<SceneFolder> {
    Ok(SceneFolder {
        dir: PathBuf::from("."),
        def: SceneDef::parse(json, "test")?,
        shader: shader.to_string(),
        pass_shaders: Vec::new(),
        script: None,
    })
}

/// Renders `frames` frames of a scene and returns the centre pixel.
fn render_center(
    api: Api,
    options: Options,
    json: &str,
    shader: &str,
    frames: u64,
) -> Result<Option<[u8; 4]>> {
    render_center_fill(api, options, json, shader, frames, true)
}

/// [`render_center`] with the Fit or Fill meta control set to `fill`.
fn render_center_fill(
    api: Api,
    options: Options,
    json: &str,
    shader: &str,
    frames: u64,
    fill: bool,
) -> Result<Option<[u8; 4]>> {
    render_center_flushing(api, options, json, shader, frames, fill, None)
}

/// [`render_center_fill`] with the flush between passes forced on or off, or
/// left as the context decides it (`None`).
fn render_center_flushing(
    api: Api,
    options: Options,
    json: &str,
    shader: &str,
    frames: u64,
    fill: bool,
    flush: Option<bool>,
) -> Result<Option<[u8; 4]>> {
    let Some(pixels) = render_output(api, options, json, shader, frames, fill, flush)? else {
        return Ok(None);
    };
    let offset = (9 * 32 + 16) * 4;
    let px = pixels
        .get(offset..offset + 4)
        .ok_or_else(|| anyhow!("readback too short"))?;
    Ok(Some([px[0], px[1], px[2], px[3]]))
}

/// The whole 32x18 output of [`render_center_flushing`], RGBA, bottom row first.
fn render_output(
    api: Api,
    options: Options,
    json: &str,
    shader: &str,
    frames: u64,
    fill: bool,
    flush: Option<bool>,
) -> Result<Option<Vec<u8>>> {
    let Some(headless) = context(api)? else {
        return Ok(None);
    };
    let gl = headless.gl();
    let mut caps = Caps::from_info(gl.info());
    if let Some(flush) = flush {
        caps.flush_between_passes = flush;
    }
    let scene = folder(json, shader)?;
    let controls = ControlBank::new(scene.def.controls.clone())?;
    let transitions: Vec<f32> = scene
        .def
        .transition_uniforms
        .iter()
        .map(|t| t.initial)
        .collect();
    let audio = vec![0.0; SCALARS.len()];
    let mut player = ScenePlayer::new(gl, &caps, &scene, [32, 18], options)?;
    player.set_fill(fill);
    for frame in 0..frames {
        player.render(&FrameInputs {
            time: frame as f32 / 60.0,
            frame,
            mouse: Mouse::default(),
            audio: &audio,
            controls: &controls,
            transitions: &transitions,
        });
    }
    if let Some(code) = gl.error() {
        return Err(anyhow!("GL error 0x{code:x}"));
    }
    Ok(Some(player.read_output()))
}

fn near(actual: u8, expected: u8) -> bool {
    actual.abs_diff(expected) <= 2
}

const BOTH: [Api; 2] = [Api::DesktopCore33, Api::Gles30];

#[test]
fn a_control_value_reaches_the_shader() -> Result<()> {
    for api in BOTH {
        let Some(px) = render_center(
            api,
            Options::default(),
            r#"{ "CONTROLS": [ {"NAME": "amount", "TYPE": "slider", "DEFAULT": 0.5} ] }"#,
            "vec4 renderMain() { return vec4(amount, 0.0, 0.0, 1.0); }",
            1,
        )?
        else {
            continue;
        };
        assert!(near(px[0], 128) && px[1] == 0, "{api:?}: got {px:?}");
    }
    Ok(())
}

#[test]
fn the_ssf_library_compiles_in_both_dialects() -> Result<()> {
    // Touch a function from every family, so the driver cannot skip
    // compiling any of them.
    let shader = r#"
        vec4 renderMain() {
            vec2 p = _uvc;
            float n = _noise(p * 3.0) + _fbm(vec3(p, TIME), 4.0) + _noise(TIME);
            vec3 c = _hsv2rgb(vec3(n, 0.8, 0.9));
            c = _hueRotate(_contrast(_saturation(c, 1.2), 1.1), 30.0);
            c = _palette(n, vec3(0.5), vec3(0.5), vec3(1.0), vec3(0.0, 0.33, 0.67)) * c;
            vec2 q = _rotate(_toRect(_toPolarTrue(p)), 45.0) + _hash22(p) * 0.0;
            float m = _mix3(0.0, 0.5, 1.0, _nsin(TIME)) * _pulse(_uv.x, 0.5, 0.5) + _smin(q.x, q.y, 8.0) * 0.0;
            vec4 e = _edgeDetectSobel(syn_FinalPass) * 0.0 + _hBlurTiltShift(syn_FinalPass, 2.0, 0.5) * 0.0;
            vec4 media = _isMediaActive() ? _loadMedia() : vec4(0.0);
            return vec4(_gamma(c, 1.0) * m + e.rgb + media.rgb + _hash44(vec4(1.0)).rgb * 0.0, 1.0);
        }"#;
    for api in BOTH {
        render_center(api, Options::default(), "{}", shader, 2)?;
    }
    Ok(())
}

/// The SSF helpers give what Synesthesia 1.25.4's engine gives, where that
/// differs from its documentation or from Strobe's earlier reading (D492).
/// Each row is a fragment shader body's colour and the expected RGB.
#[test]
fn ssf_helpers_compute_what_synesthesias_engine_computes() -> Result<()> {
    let cases: [(&str, &str, [u8; 3]); 10] = [
        (
            "3D noise is the 289 permutation hash, and _fbm is not normalised",
            "return vec4(_noise(vec3(0.0, 1.0, 0.0)), _fbm(vec3(0.0, 1.0, 0.0), 1.0), 0.0, 1.0);",
            [174, 87, 0],
        ),
        (
            "_rotate takes radians and turns clockwise",
            "vec2 a = _rotate(vec2(1.0, 0.0), PI / 2.0); vec2 b = _rotate(vec2(0.0, 1.0), PI / 2.0);\
             return vec4(a * 0.5 + 0.5, b.x * 0.5 + 0.5, 1.0);",
            [128, 0, 255],
        ),
        (
            "_pulse's and _sqPulse's size is a half-width; _triWave is -0.5 at 0",
            "return vec4(_pulse(0.6, 0.5, 0.2), _sqPulse(0.65, 0.5, 0.2), -_triWave(0.0, 1.0), 1.0);",
            [128, 255, 128],
        ),
        (
            "_toPolarTrue's angle is in turns; _uv2uvc and _uvc2uv have no aspect",
            "vec2 u = vec2(0.75, 0.25); _uv2uvc(u); vec2 c = vec2(-0.5); _uvc2uv(c);\
             return vec4(_toPolarTrue(vec2(0.0, -1.0)).y, u.x, c.x, 1.0);",
            [191, 128, 64],
        ),
        (
            "the LEGACY form adds to HSV saturation and ignores its contrast",
            "return _hueSaturationContrastLEGACY(vec4(0.5, 0.25, 0.25, 1.0), 0.0, 0.5, 3.0);",
            [128, 0, 0],
        ),
        (
            "_saturation scales HSV saturation",
            "return vec4(_saturation(vec3(0.5, 0.25, 0.25), 0.0), 1.0);",
            [128, 128, 128],
        ),
        (
            "_dichrome runs black, dark, light, white over the root of the luminance",
            "return vec4(_dichrome(vec3(0.25), vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0)), 1.0);",
            [128, 128, 0],
        ),
        (
            "_statelessContinuousChaotic is the sine of prime-weighted sines",
            "return vec4(_statelessContinuousChaotic(0.1) * 0.5 + 0.5, _statelessContinuousChaotic(0.0) + 0.5, 0.0, 1.0);",
            [223, 128, 0],
        ),
        (
            "_inRange leaves out its top end",
            "return vec4(_inRange(1.0, 0.0, 1.0), _inRange(0.0, 0.0, 1.0), _inRange(vec2(0.5), 0.0, 1.0), 1.0);",
            [0, 255, 255],
        ),
        (
            "_hueSaturationContrast scales saturation by 1 + 2.5 s|s|",
            "return _hueSaturationContrast(vec4(0.5, 0.375, 0.375, 1.0), 0.0, -0.4, 1.0);",
            [128, 108, 108],
        ),
    ];
    for api in BOTH {
        for (what, body, expected) in cases {
            let shader = format!("vec4 renderMain() {{ {body} }}");
            let Some(px) = render_center(api, Options::default(), "{}", &shader, 1)? else {
                continue;
            };
            let got = [px[0], px[1], px[2]];
            assert!(
                got.iter().zip(expected).all(|(a, b)| near(*a, b)),
                "{api:?}: {what}: got {got:?}, expected {expected:?}"
            );
        }
    }
    Ok(())
}

/// `_correctImageCoords` (and so every media helper) follows Fit or Fill as
/// `_ratioFix` does (R18, D578): on, the picture covers the frame; off, it
/// fits inside, letterboxed. It always covered.
#[test]
fn value_noise_is_continuous_across_every_cell_edge() -> Result<()> {
    // Each pixel checks 16 cells (arguments 100 to about 3700, as a scene's
    // _fbm reaches): `_noise` a thousandth either side of a cell's right and
    // top edges, and of the 1D form's, must not jump. A shared corner that two
    // cells round differently makes a step there, which `_rand`'s x43758
    // turns into a visible seam (D1088: Intel's GL and Vulkan drivers had one
    // at about a third of the edges).
    let shader = "vec4 renderMain() {\n\
        float seams = 0.0;\n\
        vec2 base = floor(_xy) * vec2(112.0, 7.0) + 100.0;\n\
        for (int k = 0; k < 16; k++) {\n\
            vec2 c = base + vec2(float(k) * 7.0, 0.0);\n\
            vec2 dx = vec2(0.001, 0.0);\n\
            vec2 dy = vec2(0.0, 0.001);\n\
            vec2 ev = c + vec2(1.0, 0.5);\n\
            vec2 eh = c + vec2(0.5, 1.0);\n\
            if (abs(_noise(ev - dx) - _noise(ev + dx)) > 0.02) { seams += 1.0; }\n\
            if (abs(_noise(eh - dy) - _noise(eh + dy)) > 0.02) { seams += 1.0; }\n\
            if (abs(_noise(c.x + 0.999) - _noise(c.x + 1.001)) > 0.02) { seams += 1.0; }\n\
        }\n\
        return vec4(min(seams, 255.0) / 255.0, 0.0, 0.0, 1.0);\n\
    }";
    for api in BOTH {
        let Some(pixels) = render_output(api, Options::default(), "{}", shader, 1, true, None)?
        else {
            continue;
        };
        let seams: u32 = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| u32::from(px[0]))
            .sum();
        assert_eq!(
            seams, 0,
            "{api:?}: value noise jumps at {seams} cell edges of 27648 checked"
        );
    }
    Ok(())
}

#[test]
fn image_coords_follow_fit_or_fill() -> Result<()> {
    // A 64x18 picture in the 32x18 frame, twice as wide in aspect. Covering
    // halves x about the centre; fitting doubles y. The offset from the
    // centre is magnified 8 times so the two read far apart.
    let shader = "vec4 renderMain() { vec2 c = (_correctImageCoords(vec2(64.0, 18.0)) - 0.5) * 8.0 + 0.5; \
                  return vec4(c, 0.0, 1.0); }";
    let (x, y) = (16.5_f64 / 32.0 - 0.5, 8.5_f64 / 18.0 - 0.5);
    let byte = |v: f64| ((v * 8.0 + 0.5) * 255.0).round() as u8;
    let cover = [byte(x * 0.5), byte(y)];
    let fit = [byte(x), byte(y * 2.0)];
    for api in BOTH {
        for (fill, expected) in [(true, cover), (false, fit)] {
            let Some(px) = render_center_fill(api, Options::default(), "{}", shader, 1, fill)?
            else {
                continue;
            };
            assert!(
                near(px[0], expected[0]) && near(px[1], expected[1]),
                "{api:?}, fill {fill}: got {px:?}, expected {expected:?}"
            );
        }
    }
    Ok(())
}

/// `_smin` stays finite wherever its inputs are: the exponential smooth
/// minimum is the log of a sum of exponentials, which in 32-bit floats
/// underflows to `log(0)` a few units from both surfaces at the usual
/// `k = 32` and overflows inside them, so a raymarcher saw infinity.
#[test]
fn smin_stays_finite_far_from_and_inside_both_surfaces() -> Result<()> {
    // 5 - ln 2 / 32, -5 - ln 2 / 32 and -ln(e^-1.6 + e^-2.4) / 8, each
    // scaled into 0..1 (a value too large to store reads 255).
    let shader = "vec4 renderMain() { return vec4(_smin(5.0, 5.0, 32.0) / 8.0, \
                  -_smin(-5.0, -5.0, 32.0) / 8.0, _smin(0.2, 0.3, 8.0), 1.0); }";
    let far = (5.0 - std::f64::consts::LN_2 / 32.0) / 8.0;
    let inside = (5.0 + std::f64::consts::LN_2 / 32.0) / 8.0;
    let near_both = -((-1.6_f64).exp() + (-2.4_f64).exp()).ln() / 8.0;
    let expected = [far, inside, near_both].map(|v| (v * 255.0).round() as u8);
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), "{}", shader, 1)? else {
            continue;
        };
        let got = [px[0], px[1], px[2]];
        assert!(
            got.iter().zip(expected).all(|(a, b)| near(*a, b)),
            "{api:?}: got {got:?}, expected {expected:?}"
        );
    }
    Ok(())
}

/// The tilt-shift blur weighs its taps as Synesthesia's engine does (D494):
/// far from `blurLoc` a step edge is blurred by the engine's Gaussian, at
/// `blurLoc` it is untouched, and the vertical form steps along y.
#[test]
fn the_tilt_shift_blur_is_the_engines() -> Result<()> {
    let json = r#"{ "PASSES": [ {"TARGET": "buf"} ] }"#;
    let shader = r#"
        vec4 renderMain() {
            if (PASSINDEX == 0) { return vec4(step(0.5, _uv.x), _uv.y, 0.0, 1.0); }
            vec4 far = _hBlurTiltShift(buf, _uv, 0.2, 0.0);
            vec4 at = _hBlurTiltShift(buf, _uv, 0.2, _uv.y);
            vec4 down = _vBlurTiltShift(buf, _uv, 0.2, 0.0);
            return vec4(far.r, at.r, down.g, 1.0);
        }"#;
    // The pixel `render_center` reads (column 16, row 9 of the readback,
    // which runs top down, so `_uv.y` is 8.5 / 18), and the engine's
    // formula there: blurAmt 0.2 is 5 taps each side, 2 pixels apart, so
    // the taps land on texels 6 to 26, and the step is 1 from texel 16.
    let (x, y) = (16.5_f64 / 32.0, 8.5_f64 / 18.0);
    let taps = 5_i32;
    let spread = f64::from(40 * taps) * (0.01 + y).powf(2.3);
    let (mut lit, mut total) = (0.0, 0.0);
    for k in -taps..=taps {
        let offset = 2.0 * f64::from(k);
        let w = (-offset * offset / spread).exp();
        let texel = ((x + offset / 32.0) * 32.0).floor();
        if texel >= 16.0 {
            lit += w;
        }
        total += w;
    }
    let expected = [
        (lit / total * 255.0).round() as u8,
        255,
        (y * 255.0).round() as u8,
    ];
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), json, shader, 1)? else {
            continue;
        };
        let got = [px[0], px[1], px[2]];
        assert!(
            got.iter().zip(expected).all(|(a, b)| near(*a, b)),
            "{api:?}: got {got:?}, the engine gives {expected:?}"
        );
    }
    Ok(())
}

#[test]
fn a_buffer_pass_feeds_the_final_pass() -> Result<()> {
    let json = r#"{ "PASSES": [ {"TARGET": "buf"} ] }"#;
    let shader = r#"
        vec4 renderMain() {
            if (PASSINDEX == 0) { return vec4(0.25, 0.5, 0.75, 1.0); }
            return texture(buf, _uv);
        }"#;
    for api in BOTH {
        for specialise_passes in [true, false] {
            let options = Options {
                specialise_passes,
                ..Options::default()
            };
            let Some(px) = render_center(api, options, json, shader, 1)? else {
                continue;
            };
            assert!(
                near(px[0], 64) && near(px[1], 128) && near(px[2], 191),
                "{api:?} specialised={specialise_passes}: got {px:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_double_buffered_pass_reads_its_previous_frame() -> Result<()> {
    let json = r#"{ "PASSES": [ {"TARGET": "acc", "DOUBLE_BUFFER": true} ] }"#;
    let shader = r#"
        vec4 renderMain() {
            if (PASSINDEX == 0) { return texture(acc, _uv) + vec4(0.1, 0.0, 0.0, 0.0); }
            return vec4(texture(acc, _uv).rgb, 1.0);
        }"#;
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), json, shader, 3)? else {
            continue;
        };
        assert!(near(px[0], 77), "{api:?}: three frames of +0.1, got {px:?}");
    }
    Ok(())
}

/// The smallest scene that failed on ANGLE over Vulkan (D1065): a one-texel
/// double-buffered `FLOAT` clock the next pass reads, in all four channels,
/// the moment it is written. There the pass after the clock sampled it
/// before the clock's draw had landed and got zeros, from the first frame to
/// the last, whatever the clock had been told to write. It passes on every
/// driver that orders its passes, with or without the flush the renderer
/// adds on that one.
#[test]
fn a_pass_reads_the_clock_pass_that_wrote_it_a_moment_before() -> Result<()> {
    let json = r#"{ "PASSES": [
        {"TARGET": "clock", "WIDTH": 1, "HEIGHT": 1, "FLOAT": true, "DOUBLE_BUFFER": true,
         "WRAP": "clamp", "FILTER": "nearest", "FULL_PRECISION": true},
        {"TARGET": "echo", "WIDTH": "$WIDTH/4", "HEIGHT": "$HEIGHT/4", "FLOAT": true,
         "WRAP": "clamp"} ] }"#;
    let shader = r#"
        vec4 renderMain() {
            if (PASSINDEX == 0) {
                vec4 prev = texelFetch(clock, ivec2(0), 0);
                return vec4(prev.x + 0.125, 0.25, 0.0, 0.5);
            }
            if (PASSINDEX == 1) { return texelFetch(clock, ivec2(0), 0); }
            vec4 e = texelFetch(echo, ivec2(0), 0);
            return vec4(e.x, e.y, e.w, 1.0);
        }"#;
    for api in BOTH {
        for flush in [None, Some(false), Some(true)] {
            let Some(px) =
                render_center_flushing(api, Options::default(), json, shader, 4, true, flush)?
            else {
                continue;
            };
            // Four frames of +0.125 is 0.5; the clock's y and w are 0.25 and 0.5.
            assert!(
                near(px[0], 128) && near(px[1], 64) && near(px[2], 128),
                "{api:?} flush={flush:?}: the echo pass must see this frame's clock, got {px:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn syn_final_pass_is_last_frames_output() -> Result<()> {
    let shader = "vec4 renderMain() { return vec4(texture(syn_FinalPass, _uv).rgb + 0.1, 1.0); }";
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), "{}", shader, 4)? else {
            continue;
        };
        assert!(near(px[0], 102), "{api:?}: four frames of +0.1, got {px:?}");
    }
    Ok(())
}

#[test]
fn real_scene_idioms_compile_on_desktop_gl() -> Result<()> {
    // Real scenes compare PASSINDEX with a float literal, rely on implicit
    // int-to-float conversion, and use texture2D. Desktop GLSL accepts all
    // three, in either PASSINDEX mode.
    let json = r#"{ "PASSES": [ {"TARGET": "firstBuffer"} ] }"#;
    let shader = r#"
        vec4 renderMain(void) {
            float scale = 2;
            if (PASSINDEX == 0.0) { return vec4(0.5 * scale * 0.5); }
            else if (PASSINDEX == 1.0) { return texture2D(firstBuffer, _uv); }
        }"#;
    for specialise_passes in [true, false] {
        let options = Options {
            specialise_passes,
            ..Options::default()
        };
        let Some(px) = render_center(Api::DesktopCore33, options, json, shader, 1)? else {
            continue;
        };
        assert!(
            near(px[0], 128),
            "specialised={specialise_passes}: got {px:?}"
        );
    }
    Ok(())
}

#[test]
fn passindex_compared_with_a_float_literal_compiles_in_both_dialects() -> Result<()> {
    // Q8: real scenes write `PASSINDEX == 0.0`, either way round, with `<`
    // and `!=` as well. Desktop GLSL converts the int; GLSL ES needs the
    // assembler's cast. Both PASSINDEX modes, both dialects, and the right
    // branch must run (a wrong cast would pick the wrong pass).
    let json = r#"{ "PASSES": [ {"TARGET": "firstBuffer"} ] }"#;
    let shader = r#"
        vec4 renderMain(void) {
            if (PASSINDEX == 0.0) { return vec4(0.25, 0.0, 0.0, 1.0); }
            if (1.0 == PASSINDEX && PASSINDEX != 0.0 && PASSINDEX > 0.5 && 0.5 < PASSINDEX) {
                return vec4(texture(firstBuffer, _uv).r * 2.0, 0.5, 0.0, 1.0);
            }
            return vec4(0.0, 0.0, 1.0, 1.0);
        }"#;
    for api in BOTH {
        for specialise_passes in [true, false] {
            let options = Options {
                specialise_passes,
                ..Options::default()
            };
            let Some(px) = render_center(api, options, json, shader, 1)? else {
                continue;
            };
            assert!(
                near(px[0], 128) && near(px[1], 128) && px[2] == 0,
                "{api:?} specialised={specialise_passes}: pass 0 wrote 0.25, the final pass doubled it; got {px:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn implicit_int_to_float_and_non_macro_if_compile_in_both_dialects() -> Result<()> {
    // D199: desktop GLSL converts int to float implicitly and real scenes
    // rely on it everywhere; GLSL ES needs every conversion written out.
    // The values check that the rewrite keeps desktop's meaning: `1 / 2` is
    // an integer division (0), and `#if` on a global reads it as 0.
    let shader = "#define STEPS 4\n\
                  float TUBE = 3.0;\n\
                  float half_of(float x) { return x / 2; }\n\
                  float sgn(float x) { return (x < 0) ? -1 : 1; }\n\
                  vec4 renderMain() {\n\
                      float s = 0;\n\
                      for (int i = 0; i < STEPS; i++) { s += i * 0.0625; }\n\
                      float r = s + 1 / 2;\n\
                      float g = clamp(half_of(1), 0, 1) * sgn(3);\n\
                  #if TUBE == 0\n\
                      float b = max(0, 0.25);\n\
                  #else\n\
                      float b = 1;\n\
                  #endif\n\
                      return vec4(r, g, b, 1);\n\
                  }\n";
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), "{}", shader, 1)? else {
            continue;
        };
        assert!(
            near(px[0], 96) && near(px[1], 128) && near(px[2], 64),
            "{api:?}: 0.375, 0.5 and 0.25; got {px:?}"
        );
    }
    Ok(())
}

#[test]
fn function_like_macros_mixing_int_and_float_compile_in_both_dialects() -> Result<()> {
    // C-02, D261: a function-like macro hides the int from the D199 pass,
    // so GLSL ES rejected `S(0, 1, x)`. ES types each call through its
    // expansion: an argument edit (`S`, `H`, `ROT`), or the call inlined
    // when the body needs one (`sat`) or a parameter is both an index and a
    // factor (`TAP`). Desktop is left as written. The values check the
    // meaning is desktop's.
    let shader = "#define S(a, b, t) smoothstep(a, b, t)\n\
                  #define ROT(a) mat2(cos(a), -sin(a), sin(a), cos(a))\n\
                  #define sat(x) clamp(x, 0, 1)\n\
                  #define H(n) fract(n * 0.5)\n\
                  const float w[2] = float[2](0.25, 0.375);\n\
                  #define TAP(i) (w[i] * i)\n\
                  vec4 renderMain() {\n\
                      float r = S(0, 1, 0.5);\n\
                      float g = sat(2.5) * TAP(1);\n\
                      float b = (ROT(0) * vec2(H(1), 0.0)).x * 0.5;\n\
                      return vec4(r, g, b, 1.0);\n\
                  }\n";
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), "{}", shader, 1)? else {
            continue;
        };
        assert!(
            near(px[0], 128) && near(px[1], 96) && near(px[2], 64),
            "{api:?}: 0.5, 0.375 and 0.25; got {px:?}"
        );
    }
    Ok(())
}

#[test]
fn a_sampler_chosen_with_a_ternary_compiles_in_both_dialects() -> Result<()> {
    // C-02, D261: GLSL forbids a sampler as an operand of `?:`, and Mesa
    // and ANGLE enforce it on both dialects. The call moves inside the
    // choice. Each pass writes one colour, and the final pass must read the
    // buffer the condition picks.
    let json = r#"{ "PASSES": [ {"TARGET": "bufA"}, {"TARGET": "bufB"} ] }"#;
    let shader = "#define PICK(i, p) texture(i == 0 ? bufA : bufB, p)\n\
                  vec4 renderMain() {\n\
                      if (PASSINDEX == 0) { return vec4(0.25, 0.0, 0.0, 1.0); }\n\
                      if (PASSINDEX == 1) { return vec4(0.0, 0.5, 0.0, 1.0); }\n\
                      int pick = int(TIME) + 1;\n\
                      vec4 a = texture(pick == 0 ? bufA : bufB, _uv);\n\
                      vec4 b = textureLod((pick == 1) ? bufA\n\
                                                      : bufB, _uv, 0);\n\
                  #ifdef GL_ES\n\
                      vec4 c = PICK(pick - 1, _uv);\n\
                  #else\n\
                      vec4 c = texture(bufA, _uv);\n\
                  #endif\n\
                      return vec4(b.r, a.g, c.r, 1.0);\n\
                  }\n";
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), json, shader, 1)? else {
            continue;
        };
        assert!(
            near(px[0], 64) && near(px[1], 128) && near(px[2], 64),
            "{api:?}: bufA's 0.25, bufB's 0.5, and bufA's 0.25 through a macro; got {px:?}"
        );
    }
    Ok(())
}

#[test]
fn a_sampler_choice_that_cannot_be_rewritten_fails_with_strobes_message_on_es() -> Result<()> {
    // Two choices in one call are not rewritten. GLSL ES rejects them
    // everywhere, so the ES program fails with Strobe's explanation at the
    // user's line, not only the driver's (D261).
    let Some(headless) = context(Api::Gles30)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let scene = SceneFolder {
        dir: PathBuf::from("."),
        def: SceneDef::parse(
            r#"{ "PASSES": [ {"TARGET": "bufA"}, {"TARGET": "bufB"} ] }"#,
            "test",
        )?,
        shader:
            "vec4 mixed(sampler2D a, sampler2D b) { return texture(a, _uv) + texture(b, _uv); }\n\
                 vec4 renderMain() {\n\
                     bool c = TIME > 1.0;\n\
                     return mixed(c ? bufA : bufB, c ? bufB : bufA);\n\
                 }\n"
            .to_string(),
        pass_shaders: Vec::new(),
        script: None,
    };
    let error = ScenePlayer::new(gl, &caps, &scene, [8, 8], Options::default())
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(
        error.contains("main.glsl:4") && error.contains("strobe: a sampler is chosen with ?:"),
        "expected Strobe's message at main.glsl:4, got: {error}"
    );
    Ok(())
}

#[test]
fn a_pass_that_reads_itself_sees_its_previous_frame_in_both_dialects() -> Result<()> {
    // D203: a single-buffered pass sampling its own target is a feedback
    // loop GL leaves undefined (NVIDIA: last frame; ANGLE/D3D11: zeros;
    // TORNADO T7). The player double-buffers it, so four frames of "+0.25"
    // accumulate to 1.0 everywhere.
    let json = r#"{ "PASSES": [ {"TARGET": "acc", "FLOAT": true, "WIDTH": 4, "HEIGHT": 4} ] }"#;
    let shader = "vec4 renderMain() {\n\
                      if (PASSINDEX == 0) { return texture(acc, _uv) + vec4(0.25); }\n\
                      return vec4(texture(acc, _uv).rgb * 0.5, 1.0);\n\
                  }\n";
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), json, shader, 4)? else {
            continue;
        };
        assert!(
            near(px[0], 128),
            "{api:?}: four frames of +0.25 make 1.0, halved to 0.5; got {px:?}"
        );
        // llvmpipe happens to read the old contents through a feedback loop,
        // so the value alone cannot tell; the buffering can.
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let player = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        assert!(
            player.is_double_buffered(0),
            "{api:?}: the self-reading pass got a second target"
        );
        let plain = folder(json, "vec4 renderMain() { return vec4(0.5); }")?;
        let player = ScenePlayer::new(gl, &caps, &plain, [32, 18], Options::default())?;
        assert!(
            !player.is_double_buffered(0),
            "{api:?}: a pass that does not read itself keeps one"
        );
    }
    Ok(())
}

#[test]
fn a_non_constant_global_initializer_compiles_in_both_dialects() -> Result<()> {
    // D192: real scenes open with `vec4 iMouse = vec4(MouseXY*RENDERSIZE,
    // ...)`. GLSL ES rejects a global initializer that is not constant; the
    // assembler moves it into main, in order, so a later global can use an
    // earlier one. MouseXY 0.5 gives (0.5, 0.5), halved to (0.25, 0.25).
    let json = r#"{ "CONTROLS": [ {"NAME": "MouseXY", "TYPE": "xy", "DEFAULT": [0.5, 0.5]} ] }"#;
    let shader = "vec4 iMouse = vec4(MouseXY * RENDERSIZE, 0.0, 0.0);\n\
                  vec2 halved = iMouse.xy / RENDERSIZE * 0.5;\n\
                  vec4 renderMain() { return vec4(halved, 0.0, 1.0); }\n";
    for api in BOTH {
        for specialise_passes in [true, false] {
            let options = Options {
                specialise_passes,
                ..Options::default()
            };
            let Some(px) = render_center(api, options, json, shader, 1)? else {
                continue;
            };
            assert!(
                near(px[0], 64) && near(px[1], 64),
                "{api:?} specialised={specialise_passes}: 0.5 * 0.5 in both channels; got {px:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_global_initialized_from_the_coordinates_sees_them_in_both_dialects() -> Result<()> {
    // D293: a global set from `_uv` was read before main set `_uv`, so on
    // desktop it was (0, 0) on every pixel and the scene rendered black.
    // Near the centre `_uv` is about (0.5, 0.5), so red is about 128 and
    // green about 64 (the 32x18 target's centre pixel is half a texel off
    // either way); broken, both are 0. `t0` is TIME, 0.
    let shader = "vec2 uv = _uv;\nvec2 half_uv = uv * 0.5;\nfloat t0 = TIME;\n\
                  vec4 renderMain() { return vec4(uv.x, half_uv.y, t0, 1.0); }\n";
    for api in BOTH {
        for specialise_passes in [true, false] {
            let options = Options {
                specialise_passes,
                ..Options::default()
            };
            let Some(px) = render_center(api, options, "{}", shader, 1)? else {
                continue;
            };
            assert!(
                (112..=144).contains(&px[0]) && (48..=80).contains(&px[1]),
                "{api:?} specialised={specialise_passes}: uv is the pixel's, not (0, 0); got {px:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn pow_keeps_its_value_in_both_dialects_where_drivers_agree() -> Result<()> {
    // D301: ES writes pow(x, y) as exp2(log2(x) * (y)), the native drivers'
    // sequence, so a negative base is NaN there as on native rather than
    // Direct3D's |x|^y. Where pow is defined nothing may change. TIME is 0
    // at frame 0, so the bases come from a uniform and are not folded:
    // red 0.25^0.5, green (-0.5)^2 (an integer power keeps its sign rule),
    // blue clamp(pow(-0.25, 0.5)), the idiom a reaction-diffusion scene
    // feeds itself with: NaN, which clamp turns into 0.
    let shader = "float a = pow(TIME + 0.25, 0.5);\n\
                  vec4 renderMain() {\n\
                  \x20   float b = pow(TIME - 0.5, 2.0);\n\
                  \x20   float c = clamp(pow(TIME - 0.25, 0.5), 0.0, 1.0);\n\
                  \x20   return vec4(a, b, c, 1.0);\n\
                  }\n";
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), "{}", shader, 1)? else {
            continue;
        };
        assert!(
            near(px[0], 128) && near(px[1], 64) && px[2] == 0,
            "{api:?}: 0.5, 0.25 and 0; got {px:?}"
        );
    }
    Ok(())
}

#[test]
fn a_pow_in_a_const_initializer_compiles_in_both_dialects() -> Result<()> {
    // D740: the ES rewrite turned `pow` into a call to `strobe_pow` (D700)
    // inside a `const` initializer too, which is then not a constant
    // expression, and the scene failed to compile on ES. sqrt(3) / 4 is
    // 0.433, red 110.
    let shader = "const float A = 3.0;\nconst float B = pow(A, 0.5);\n\
                  vec4 renderMain() { return vec4(B / 4.0, 0.0, 0.0, 1.0); }\n";
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), "{}", shader, 1)? else {
            continue;
        };
        assert!(near(px[0], 110), "{api:?}: sqrt(3) / 4; got {px:?}");
    }
    Ok(())
}

#[test]
fn a_pow_in_a_macro_a_const_uses_compiles_in_both_dialects() -> Result<()> {
    // D857: `K` expands into a `const` initializer, so the ES rewrite must
    // leave its `pow` alone (D740 did so for a `pow` written in the const
    // itself). sqrt(3) / 4 is 0.433, red 110.
    let shader = "const float A = 3.0;\n#define K pow(A, 0.5)\nconst float B = K;\n\
                  vec4 renderMain() { return vec4(B / 4.0, 0.0, 0.0, 1.0); }\n";
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), "{}", shader, 1)? else {
            continue;
        };
        assert!(near(px[0], 110), "{api:?}: sqrt(3) / 4; got {px:?}");
    }
    Ok(())
}

#[test]
fn the_output_is_opaque_and_buffer_passes_keep_their_alpha() -> Result<()> {
    // D192: Synesthesia's `hello_world_start` returns vec4(1, 0, 0, 0) and is
    // meant to be red. The final pass is made opaque; a buffer pass keeps
    // its alpha, which scenes use as data (here 0.25, read back as red).
    let json = r#"{ "PASSES": [ {"TARGET": "data"} ] }"#;
    let shader = "vec4 renderMain() {\n\
                  if (PASSINDEX == 0) { return vec4(0.0, 0.0, 0.0, 0.25); }\n\
                  return vec4(texture(data, _uv).a, 0.0, 0.0, 0.0); }\n";
    for api in BOTH {
        for specialise_passes in [true, false] {
            let options = Options {
                specialise_passes,
                ..Options::default()
            };
            let Some(px) = render_center(api, options, json, shader, 1)? else {
                continue;
            };
            assert!(
                near(px[0], 64) && px[3] == 255,
                "{api:?} specialised={specialise_passes}: buffer alpha 0.25 reaches the final pass, which is opaque; got {px:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn int_passindex_comparisons_still_compile_in_both_dialects() -> Result<()> {
    // The fix-up must not disturb the int idiom (R4) or other uses.
    let json = r#"{ "PASSES": [ {"TARGET": "firstBuffer"} ] }"#;
    let shader = r#"
        vec4 renderMain(void) {
            if (PASSINDEX == 0) { return vec4(0.25, 0.0, 0.0, 1.0); }
            float p = float(PASSINDEX);
            return vec4(texture(firstBuffer, _uv).r * 2.0, p * 0.5, 0.0, 1.0);
        }"#;
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), json, shader, 1)? else {
            continue;
        };
        assert!(near(px[0], 128) && near(px[1], 128), "{api:?}: got {px:?}");
    }
    Ok(())
}

#[test]
fn a_compile_error_points_at_main_glsl() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let scene = folder("{}", "vec4 renderMain() {\n    return undefinedThing;\n}\n")?;
    let error = ScenePlayer::new(gl, &caps, &scene, [8, 8], Options::default())
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(
        error.contains("main.glsl:2"),
        "expected a main.glsl:2 location, got: {error}"
    );
    Ok(())
}

#[test]
fn a_compile_error_names_the_users_column_when_the_driver_gives_one() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    // The assembler writes `1` as `1.0` before the error, so the driver's
    // column is two bytes to the right of the user's.
    let line = "    float x = 1; return vec4(x) + undefinedThing;";
    let shader = format!("vec4 renderMain() {{\n{line}\n}}\n");
    let scene = folder("{}", &shader)?;
    let error = ScenePlayer::new(gl, &caps, &scene, [8, 8], Options::default())
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    let wanted = line.find("undefinedThing").map_or(0, |at| at + 1);
    // Mesa's `1:2(C)` gives a column; other drivers name the line only.
    if error.contains(" 1:2(") {
        assert!(
            error.contains(&format!("main.glsl:2:{wanted}: ")),
            "expected main.glsl:2:{wanted}, the column on the user's line, got: {error}"
        );
    } else {
        assert!(
            error.contains("main.glsl:2: "),
            "a driver without columns: the line alone, got: {error}"
        );
    }
    Ok(())
}

/// Reads both audio textures at the middle of the frame: spectrum in red,
/// level trail in green. Written for both dialects with one `#ifdef`,
/// because GLES has no `sampler1D`.
const AUDIO_PROBE: &str = r#"
    #ifdef GL_ES
    #define SPEC(x) texture(syn_Spectrum, vec2(x, 0.5))
    #define TRAIL(x) texture(syn_LevelTrail, vec2(x, 0.5))
    #else
    #define SPEC(x) texture(syn_Spectrum, x)
    #define TRAIL(x) texture(syn_LevelTrail, x)
    #endif
    vec4 renderMain() { return vec4(SPEC(0.5).r, TRAIL(0.5).g, SPEC(0.5).a, 1.0); }
"#;

#[test]
fn uploaded_audio_texels_reach_the_spectrum_and_trail_samplers() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder("{}", AUDIO_PROBE)?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let audio = vec![0.0; SCALARS.len()];
        let mut player = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        // A width other than the 256 the player starts with, to cover the
        // reallocation path as well.
        for width in [256_usize, 64] {
            let spectrum = vec![[0.5, 0.0, 0.0, 1.0]; width];
            let trail = vec![[0.0, 0.25, 0.0, 0.0]; width];
            player.upload_audio(&AudioTextures {
                spectrum: &spectrum,
                level_trail: &trail,
                shadertoy: None,
            });
            player.render(&FrameInputs {
                time: 0.0,
                frame: 0,
                mouse: Mouse::default(),
                audio: &audio,
                controls: &controls,
                transitions: &[],
            });
            if let Some(code) = gl.error() {
                return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
            }
            let pixels = player.read_output();
            let offset = (9 * 32 + 16) * 4;
            let px = pixels
                .get(offset..offset + 3)
                .ok_or_else(|| anyhow!("readback too short"))?;
            assert!(
                near(px[0], 128) && near(px[1], 64) && near(px[2], 255),
                "{api:?} width {width}: spectrum r 0.5, trail g 0.25, wave a 1.0; got {px:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_scene_that_ignores_the_audio_textures_never_uploads_them() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let scene = folder("{}", "vec4 renderMain() { return vec4(1.0); }")?;
    let mut player = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
    // Nothing to assert on pixels: the point is that a mismatched width
    // (which would reallocate) is harmless and raises no GL error.
    player.upload_audio(&AudioTextures {
        spectrum: &[[1.0; 4]; 7],
        level_trail: &[[1.0; 4]; 7],
        shadertoy: None,
    });
    assert!(gl.error().is_none(), "an unused upload must be a no-op");
    Ok(())
}

#[test]
fn the_gpu_timer_reports_results_without_ever_waiting() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let Some(mut timer) = GpuTimer::new(gl, &caps) else {
            strobe_gfx::skip::note(format_args!("{api:?} has no GPU timer queries"));
            continue;
        };
        let scene = folder("{}", "vec4 renderMain() { return vec4(TIME); }")?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let audio = vec![0.0; SCALARS.len()];
        let mut player = ScenePlayer::new(gl, &caps, &scene, [64, 36], Options::default())?;
        let mut samples = Vec::new();
        for frame in 0..12_u64 {
            timer.begin();
            player.render(&FrameInputs {
                time: frame as f32 / 60.0,
                frame,
                mouse: Mouse::default(),
                audio: &audio,
                controls: &controls,
                transitions: &[],
            });
            timer.end();
            timer.poll(|ms| samples.push(ms));
            assert!(
                timer.in_flight() <= strobe_gfx::timing::SLOTS,
                "{api:?}: never more than the ring holds"
            );
        }
        // Let the GPU finish, then every outstanding result is readable.
        gl.finish();
        timer.poll(|ms| samples.push(ms));
        assert!(
            !samples.is_empty(),
            "{api:?}: at least one measurement must come back"
        );
        assert!(
            samples.iter().all(|ms| ms.is_finite() && *ms >= 0.0),
            "{api:?}: samples are finite and non-negative: {samples:?}"
        );
        assert_eq!(timer.in_flight(), 0, "{api:?}: everything was drained");
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

#[test]
fn a_playing_scene_asks_the_driver_nothing() -> Result<()> {
    // A buffer pass, a double-buffered one, the previous output, the GPU
    // timer and the final-pass readback: everything a frame can touch.
    let json = r#"{ "PASSES": [ {"TARGET": "buf"}, {"TARGET": "acc", "DOUBLE_BUFFER": true} ] }"#;
    let shader = r#"
        vec4 renderMain() {
            if (PASSINDEX == 0) { return vec4(TIME, 0.5, 0.75, 1.0); }
            if (PASSINDEX == 1) { return texture(acc, _uv) * 0.5 + texture(buf, _uv) * 0.5; }
            return vec4(texture(acc, _uv).rgb + texture(syn_FinalPass, _uv).rgb * 0.1, 1.0);
        }"#;
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [64, 36], Options::default())?;
        player.enable_final_pass_readback()?;
        let mut timer = GpuTimer::new(gl, &caps);
        let loaded = gl.state_queries();
        for frame in 0..30_u64 {
            if let Some(timer) = timer.as_mut() {
                timer.begin();
            }
            render_frame(&mut player, &controls, frame);
            if let Some(timer) = timer.as_mut() {
                timer.end();
                timer.poll(|_| {});
            }
        }
        assert_eq!(
            gl.state_queries(),
            loaded,
            "{api:?}: frames queried the driver {} time(s) after load (D497)",
            gl.state_queries() - loaded
        );
        assert!(
            gl.state_queries() > 0,
            "{api:?}: loading resolves uniforms, so the counter must have counted"
        );
    }
    Ok(())
}

std::thread_local! {
    /// What [`record_pass`] was told on this thread.
    static PASSES_SEEN: std::cell::RefCell<Vec<Option<u32>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The pass observer for [`each_pass_is_announced_and_the_frame_end_clears_it`].
/// Tests share the process and its one observer, so each records on its own
/// thread and reads back only what its own frames said.
fn record_pass(pass: Option<u32>) {
    PASSES_SEEN.with(|seen| seen.borrow_mut().push(pass));
}

/// The player tells the app which pass it is drawing, for the crash
/// report's `pass` line, and that none is once the frame is drawn (D811,
/// R-04): `context::note_pass` was never called, so reports had no pass.
#[test]
fn each_pass_is_announced_and_the_frame_end_clears_it() -> Result<()> {
    // Another test binary may not set it; this one sets it once, here.
    strobe_gfx::player::observe_passes(record_pass);
    let json = r#"{ "PASSES": [ {"TARGET": "a"}, {"TARGET": "b"} ] }"#;
    let shader = "vec4 renderMain() { return vec4(float(PASSINDEX) / 2.0, 0.0, 0.0, 1.0); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(Vec::new())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        PASSES_SEEN.with(|seen| seen.borrow_mut().clear());
        render_frame(&mut player, &controls, 0);
        render_frame(&mut player, &controls, 1);
        let seen = PASSES_SEEN.with(|seen| seen.borrow().clone());
        let frame = [Some(0), Some(1), Some(2), None];
        assert_eq!(
            seen,
            [frame, frame].concat(),
            "{api:?}: two buffer passes and the final one, then none, each frame"
        );
    }
    Ok(())
}

/// Renders `frames` frames of `scene` and returns the centre pixel, with
/// the player available to `before` for per-frame setup.
fn render_folder(
    api: Api,
    options: Options,
    scene: &SceneFolder,
    frames: u64,
    mut before: impl FnMut(&mut ScenePlayer),
) -> Result<Option<[u8; 4]>> {
    let Some(headless) = context(api)? else {
        return Ok(None);
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let controls = ControlBank::new(scene.def.controls.clone())?;
    let audio = vec![0.0; SCALARS.len()];
    let mut player = ScenePlayer::new(gl, &caps, scene, [32, 18], options)?;
    for frame in 0..frames {
        before(&mut player);
        player.render(&FrameInputs {
            time: frame as f32 / 60.0,
            frame,
            mouse: Mouse::default(),
            audio: &audio,
            controls: &controls,
            transitions: &[],
        });
    }
    if let Some(code) = gl.error() {
        return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
    }
    let pixels = player.read_output();
    let offset = (9 * 32 + 16) * 4;
    let px = pixels
        .get(offset..offset + 4)
        .ok_or_else(|| anyhow!("readback too short"))?;
    Ok(Some([px[0], px[1], px[2], px[3]]))
}

/// A scene whose passes each have their own source file.
fn per_pass_folder(json: &str, sources: &[&str]) -> Result<SceneFolder> {
    Ok(SceneFolder {
        dir: PathBuf::from("."),
        def: SceneDef::parse(json, "test")?,
        shader: sources.last().copied().unwrap_or_default().to_string(),
        pass_shaders: sources.iter().map(|s| (*s).to_string()).collect(),
        script: None,
    })
}

const TWO_PASSES: &str = r#"{ "PASSES": [ {"TARGET": "buf"} ],
    "PASS_SOURCES": ["passes/buf.glsl", "main.glsl"] }"#;

#[test]
fn pass_sources_give_each_pass_its_own_program_even_with_colliding_names() -> Result<()> {
    // Both files define `tint` and `K` differently. One shared program could
    // not hold both; asking for one anyway must fall back to per-pass.
    let scene = per_pass_folder(
        TWO_PASSES,
        &[
            "const float K = 0.25;\nvec3 tint() { return vec3(K, 0.0, 0.0); }\n\
             vec4 renderMain() { return vec4(tint(), 1.0); }",
            "const float K = 0.5;\nvec3 tint() { return vec3(0.0, K, 0.0); }\n\
             vec4 renderMain() { return vec4(texture(buf, _uv).rgb + tint(), 1.0); }",
        ],
    )?;
    for api in BOTH {
        for specialise_passes in [true, false] {
            let options = Options {
                specialise_passes,
                ..Options::default()
            };
            let Some(px) = render_folder(api, options, &scene, 1, |_| {})? else {
                continue;
            };
            assert!(
                near(px[0], 64) && near(px[1], 128) && px[2] == 0,
                "{api:?} specialise_passes={specialise_passes}: red from the buffer's K, \
                 green from the final pass's K; got {px:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_build_begun_polled_and_finished_draws_what_a_plain_build_draws() -> Result<()> {
    // The hand load's path (D555): the shaders are handed to the driver,
    // polled, and finished later. On a driver that compiles in the
    // background `ready` turns true on its own; elsewhere it already is.
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = per_pass_folder(
            TWO_PASSES,
            &[
                "vec4 renderMain() { return vec4(0.0, 1.0, 0.0, 1.0); }",
                "vec4 renderMain() { return vec4(texture(buf, _uv).g, 0.0, 0.0, 1.0); }",
            ],
        )?;
        let pending = ScenePlayer::begin(gl, &caps, &scene, [8, 8], Options::default(), &[])?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !pending.ready(gl) {
            if std::time::Instant::now() > deadline {
                return Err(anyhow!("{api:?}: the driver never finished the programs"));
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let mut begun = pending.finish(gl, &caps)?;
        let mut plain = ScenePlayer::new(gl, &caps, &scene, [8, 8], Options::default())?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let audio = vec![0.0; SCALARS.len()];
        let mut drawn = Vec::new();
        for player in [&mut begun, &mut plain] {
            player.render(&FrameInputs {
                time: 0.0,
                frame: 0,
                mouse: Mouse::default(),
                audio: &audio,
                controls: &controls,
                transitions: &[],
            });
            drawn.push(player.read_output().get(0..4).map(<[u8]>::to_vec));
        }
        assert_eq!(
            drawn.first(),
            drawn.get(1),
            "{api:?}: a begun build draws what a plain one draws"
        );
        assert_eq!(
            drawn
                .first()
                .cloned()
                .flatten()
                .and_then(|px| px.first().copied()),
            Some(255),
            "{api:?}: the final pass read the buffer pass's green into red"
        );

        // A broken pass is still named, at its own line, when finished.
        let broken = per_pass_folder(
            TWO_PASSES,
            &[
                "vec4 renderMain() {\n    return vec4(1.0);\n}\n",
                "// line 1\n// line 2\nvec4 renderMain() {\n    return missingThing;\n}\n",
            ],
        )?;
        let error = ScenePlayer::begin(gl, &caps, &broken, [8, 8], Options::default(), &[])
            .and_then(|pending| pending.finish(gl, &caps))
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(
            error.contains("pass 1") && error.contains("main.glsl:4"),
            "{api:?}: expected pass 1, main.glsl:4 after a begun build, got: {error}"
        );
    }
    Ok(())
}

#[test]
fn a_compile_error_names_the_pass_file_and_its_own_line() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());

    let scene = per_pass_folder(
        TWO_PASSES,
        &[
            "vec4 renderMain() {\n    return vec4(1.0);\n}\n",
            "// line 1\n// line 2\nvec4 renderMain() {\n    return missingThing;\n}\n",
        ],
    )?;
    let error = ScenePlayer::new(gl, &caps, &scene, [8, 8], Options::default())
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    // The scene's PASS_SOURCES entry for the final pass is main.glsl, and
    // the error is on that file's line 4.
    assert!(
        error.contains("pass 1") && error.contains("main.glsl:4"),
        "expected pass 1, main.glsl:4, got: {error}"
    );

    let scene = per_pass_folder(
        TWO_PASSES,
        &[
            "vec4 renderMain() {\n    return nope;\n}\n",
            "vec4 renderMain() { return vec4(1.0); }",
        ],
    )?;
    let error = ScenePlayer::new(gl, &caps, &scene, [8, 8], Options::default())
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(
        error.contains("pass 0") && error.contains("passes/buf.glsl:2"),
        "expected pass 0, passes/buf.glsl:2, got: {error}"
    );
    Ok(())
}

#[test]
fn strobe_date_is_the_date_the_host_set() -> Result<()> {
    let shader = "vec4 renderMain() { return vec4(strobe_Date.x / 4096.0, strobe_Date.y / 16.0, \
                  strobe_Date.z / 32.0, 1.0); }";
    for api in BOTH {
        let scene = folder("{}", shader)?;
        let Some(px) = render_folder(api, Options::default(), &scene, 1, |player| {
            player.set_date([2048.0, 8.0, 16.0, 0.0]);
        })?
        else {
            continue;
        };
        assert!(
            near(px[0], 128) && near(px[1], 128) && near(px[2], 128),
            "{api:?}: year 2048/4096, month 8/16, day 16/32 should all be half; got {px:?}"
        );
    }
    Ok(())
}

#[test]
fn a_full_precision_pass_keeps_counting_where_half_floats_stall() -> Result<()> {
    // 0.25 a frame for 2400 frames reaches 600. A 16-bit float cannot hold
    // 600.25 (its spacing there is 0.5), so it would stall near 512.
    let shader = "vec4 renderMain() {\n\
        if (PASSINDEX == 0) { return texture(acc, vec2(0.5)) + vec4(0.25, 0.0, 0.0, 0.0); }\n\
        return vec4(texture(acc, vec2(0.5)).r / 1024.0, 0.0, 0.0, 1.0); }";
    for (full, expected) in [(true, 149_u8), (false, 128)] {
        let json = format!(
            r#"{{ "PASSES": [ {{"TARGET": "acc", "DOUBLE_BUFFER": true, "WIDTH": 1,
                 "HEIGHT": 1, "FILTER": "nearest", "FULL_PRECISION": {full}}} ] }}"#
        );
        let scene = folder(&json, shader)?;
        let Some(px) = render_folder(Api::DesktopCore33, Options::default(), &scene, 2400, |_| {})?
        else {
            return Ok(());
        };
        // 600 / 1024 is 149.4 of 255; stalled at 512 it is 127.5.
        assert!(
            px[0].abs_diff(expected) <= 2,
            "full_precision={full}: expected about {expected}, got {px:?}"
        );
    }
    Ok(())
}

#[test]
fn a_fixed_size_pass_keeps_its_grid_when_the_output_resizes() -> Result<()> {
    // The pass writes its own RENDERSIZE; the final pass shows it. Design
    // 64x36 with a 16x8 pass: followed in proportion (D11) it is 12x6 at the
    // 48x27 the player is resized to, and FIXED_SIZE keeps it 16x8 (D191).
    let shader = "vec4 renderMain() {\n\
        if (PASSINDEX == 0) { return vec4(RENDERSIZE / 255.0, 0.0, 1.0); }\n\
        return vec4(texture(grid, vec2(0.5)).rg, 0.0, 1.0); }";
    for api in BOTH {
        for (fixed, expected) in [(true, [16_u8, 8]), (false, [12, 6])] {
            let json = format!(
                r#"{{ "WIDTH": 64, "HEIGHT": 36, "PASSES": [ {{"TARGET": "grid",
                     "WIDTH": 16, "HEIGHT": 8, "FILTER": "nearest", "FIXED_SIZE": {fixed}}} ] }}"#
            );
            let scene = folder(&json, shader)?;
            let Some(px) = render_folder(api, Options::default(), &scene, 3, |player| {
                if let Err(error) = player.resize_keeping([48, 27]) {
                    eprintln!("resize failed: {error}");
                }
            })?
            else {
                return Ok(());
            };
            assert_eq!(
                [px[0], px[1]],
                expected,
                "{api:?} FIXED_SIZE={fixed}: the pass's RENDERSIZE"
            );
        }
    }
    Ok(())
}

/// A scene that is original to this repository and shaped like the ones
/// D280 is about: a root `WIDTH`/`HEIGHT`, a FLOAT nearest-filtered buffer
/// pass with the same literal size (absolute pixels, D194), and a final pass
/// that reads it with `texelFetch(grad, ivec2(_xy), 0)`. The buffer holds
/// `_xy / (1920, 1080)`, so the picture is a gradient from 0 to 1 only if the
/// final pass addresses the whole buffer.
const PINNED_GRADIENT_JSON: &str = r#"{ "WIDTH": 1920, "HEIGHT": 1080,
    "PASSES": [ {"TARGET": "grad", "WIDTH": 1920, "HEIGHT": 1080, "FLOAT": true,
                 "FILTER": "nearest", "WRAP": "clamp"} ] }"#;

const PINNED_GRADIENT_SHADER: &str = "vec4 renderMain() {\n\
    if (PASSINDEX == 0) { return vec4(_xy / vec2(1920.0, 1080.0), 0.0, 1.0); }\n\
    return vec4(texelFetch(grad, ivec2(_xy), 0).rg, 0.0, 1.0); }";

/// Checks the output of the gradient scene covers the whole gradient: the
/// pixel at fraction `(fx, fy)` across and up the picture holds roughly
/// `(fx, fy)`.
fn assert_covers_the_gradient(player: &ScenePlayer, size: [i32; 2], label: &str) -> Result<()> {
    let [width, height] = player.render_size();
    assert_eq!(
        [width, height],
        size,
        "{label}: the final pass renders at {size:?}"
    );
    let pixels = player.read_output();
    for (fx, fy) in [
        (0.01, 0.01),
        (0.99, 0.01),
        (0.01, 0.99),
        (0.99, 0.99),
        (0.5, 0.5),
        (0.25, 0.75),
    ] {
        let x = ((width as f32 * fx) as usize).min(width as usize - 1);
        // The readback is top row first, the gradient grows upward.
        let y = ((height as f32 * (1.0 - fy)) as usize).min(height as usize - 1);
        let offset = (y * width as usize + x) * 4;
        let px = pixels
            .get(offset..offset + 4)
            .ok_or_else(|| anyhow!("{label}: readback too short"))?;
        let expect = |fraction: f32| (fraction * 255.0).round() as i32;
        assert!(
            (i32::from(px[0]) - expect(fx)).abs() <= 3
                && (i32::from(px[1]) - expect(fy)).abs() <= 3,
            "{label}: at ({fx}, {fy}) of the picture expected about ({}, {}), got {px:?}; \
             a final pass smaller than the buffer would show only its corner",
            expect(fx),
            expect(fy)
        );
    }
    Ok(())
}

#[test]
fn a_final_pass_reading_a_root_sized_literal_pass_covers_it_at_any_render_scale() -> Result<()> {
    // D280. The window is 960x540; render scale 1.0 asks for that, 0.5 for
    // 480x270, and a resize between them must not change the picture.
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(PINNED_GRADIENT_JSON, PINNED_GRADIENT_SHADER)?;
        assert_eq!(
            strobe_scene::pin::pinned_size(&scene),
            Some([1920, 1080]),
            "{api:?}: the scene pins its final pass"
        );
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let audio = vec![0.0; SCALARS.len()];
        let mut player = ScenePlayer::new(gl, &caps, &scene, [960, 540], Options::default())?;
        assert_eq!(
            player.requested_size(),
            [960, 540],
            "{api:?}: the request is remembered"
        );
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
        draw(&mut player);
        draw(&mut player);
        assert_covers_the_gradient(
            &player,
            [1920, 1080],
            &format!("{api:?} at render scale 1.0"),
        )?;

        player.resize([480, 270])?;
        assert_eq!(
            player.requested_size(),
            [480, 270],
            "{api:?}: the new request is remembered"
        );
        draw(&mut player);
        draw(&mut player);
        assert_covers_the_gradient(
            &player,
            [1920, 1080],
            &format!("{api:?} at render scale 0.5"),
        )?;

        player.resize_keeping([240, 135])?;
        draw(&mut player);
        assert_covers_the_gradient(
            &player,
            [1920, 1080],
            &format!("{api:?} at render scale 0.25"),
        )?;
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

/// The gradient from `RENDERSIZE`, read texel by texel: a scene that names
/// its frame's pixels in `scene.json` only.
const SCALABLE_GRADIENT_SHADER: &str = "vec4 renderMain() {\n\
    if (PASSINDEX == 0) { return vec4(_xy / RENDERSIZE, 0.0, 1.0); }\n\
    return vec4(texelFetch(grad, ivec2(_xy), 0).rg, 0.0, 1.0); }";

#[test]
fn a_root_sized_literal_pass_shrinks_with_the_scale_and_still_covers_the_picture() -> Result<()> {
    // D1240. The frame and the final pass pinned to it take one factor, so a
    // texel read lands on its own texel at every scale, and at 1 the scene
    // draws exactly what it did. A scene that writes 1920 in its shader does
    // not follow.
    const HALF: [i32; 2] = [960, 540];
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let audio = vec![0.0; SCALARS.len()];
        let draw = |player: &mut ScenePlayer, controls: &ControlBank| {
            for frame in 0..2_u64 {
                player.render(&FrameInputs {
                    time: frame as f32 / 60.0,
                    frame,
                    mouse: Mouse::default(),
                    audio: &audio,
                    controls,
                    transitions: &[],
                });
            }
        };
        let scene = folder(PINNED_GRADIENT_JSON, SCALABLE_GRADIENT_SHADER)?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, HALF, Options::default())?;
        assert_eq!(player.ignores_scale(), None, "{api:?}: it can follow");
        draw(&mut player, &controls);
        assert_covers_the_gradient(&player, [1920, 1080], &format!("{api:?} as loaded"))?;
        let full = player.read_output();

        player.resize_at([480, 270], 0.5)?;
        assert!(player.is_sized([480, 270], 0.5), "{api:?}: sized as asked");
        assert_eq!(
            player.target_sizes().first().copied().flatten(),
            Some(HALF),
            "{api:?}: the literal pass is a quarter of the pixels"
        );
        draw(&mut player, &controls);
        assert_covers_the_gradient(&player, HALF, &format!("{api:?} at scale 0.5"))?;

        // A plain resize and a restart keep the scale in force.
        player.resize([240, 135])?;
        player.restart()?;
        draw(&mut player, &controls);
        assert_covers_the_gradient(&player, HALF, &format!("{api:?} after a restart"))?;

        player.resize_keeping_at([720, 405], 0.75)?;
        draw(&mut player, &controls);
        assert_covers_the_gradient(&player, [1440, 810], &format!("{api:?} at 0.75"))?;

        // The scale alone, with the same request, and never past the frame.
        player.reallocate_at([720, 405], 2.0)?;
        draw(&mut player, &controls);
        assert!(
            player.read_output() == full,
            "{api:?}: back at 1 the picture is the same byte for byte"
        );

        let held = folder(PINNED_GRADIENT_JSON, PINNED_GRADIENT_SHADER)?;
        let mut player = ScenePlayer::new(gl, &caps, &held, HALF, Options::default())?;
        assert_eq!(player.ignores_scale(), Some([1920, 1080]), "{api:?}: held");
        player.resize_at([480, 270], 0.5)?;
        assert!(player.is_sized([480, 270], 0.5), "{api:?}: nothing owed");
        assert_eq!(player.render_size(), [1920, 1080], "{api:?}: its own size");
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

/// The gradient scene's final pass sampling the buffer by uv instead, as
/// most root-sized-pass scenes do: it reads the whole buffer at any size.
const UV_GRADIENT_SHADER: &str = "vec4 renderMain() {\n\
    if (PASSINDEX == 0) { return vec4(_xy / vec2(1920.0, 1080.0), 0.0, 1.0); }\n\
    return vec4(texture(grad, _uv).rg, 0.0, 1.0); }";

#[test]
fn a_scene_without_a_texel_read_root_sized_literal_pass_still_follows_the_render_scale()
-> Result<()> {
    // The other side of D280: the pin is for scenes whose passes demand it.
    // A 1920x1080 literal pass in a scene that never wrote a root size, a
    // root-sized one that is an expression, or a root-sized literal one the
    // final pass samples by uv, renders at the size it is asked.
    for (json, shader) in [
        (
            r#"{ "PASSES": [ {"TARGET": "grad", "WIDTH": 1920, "HEIGHT": 1080} ] }"#,
            PINNED_GRADIENT_SHADER,
        ),
        (
            r#"{ "WIDTH": 1920, "HEIGHT": 1080,
                 "PASSES": [ {"TARGET": "grad", "WIDTH": "$WIDTH", "HEIGHT": "$HEIGHT"} ] }"#,
            PINNED_GRADIENT_SHADER,
        ),
        (PINNED_GRADIENT_JSON, UV_GRADIENT_SHADER),
    ] {
        for api in BOTH {
            let Some(headless) = context(api)? else {
                continue;
            };
            let gl = headless.gl();
            let caps = Caps::from_info(gl.info());
            let scene = folder(json, shader)?;
            let mut player = ScenePlayer::new(gl, &caps, &scene, [64, 36], Options::default())?;
            assert_eq!(player.render_size(), [64, 36], "{api:?}: as asked");
            player.resize([32, 18])?;
            assert_eq!(player.render_size(), [32, 18], "{api:?}: follows a resize");
            assert_eq!(player.pinned_size(), None, "{api:?}: nothing pinned");
            if shader == UV_GRADIENT_SHADER {
                // Sampled by uv, the buffer shows whole at a smaller size.
                player.resize([480, 270])?;
                let controls = ControlBank::new(scene.def.controls.clone())?;
                let audio = vec![0.0; SCALARS.len()];
                for frame in 0..2_u64 {
                    player.render(&FrameInputs {
                        time: frame as f32 / 60.0,
                        frame,
                        mouse: Mouse::default(),
                        audio: &audio,
                        controls: &controls,
                        transitions: &[],
                    });
                }
                assert_covers_the_gradient(&player, [480, 270], &format!("{api:?} by uv"))?;
            }
        }
    }
    Ok(())
}

#[test]
fn image_wrap_filter_and_vflip_options_are_honoured() -> Result<()> {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("image-options");
    std::fs::create_dir_all(&dir)?;
    // One column, two rows: red on top, blue underneath.
    let mut picture = image::RgbaImage::new(1, 2);
    picture.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    picture.put_pixel(0, 1, image::Rgba([0, 0, 255, 255]));
    picture.save(dir.join("two.png"))?;
    let shader = "vec4 renderMain() { return vec4(texture(pic, vec2(0.5, 0.9)).rgb, 1.0); }";
    for (vflip, expected) in [(true, [255_u8, 0]), (false, [0, 255])] {
        let json = format!(
            r#"{{ "IMAGES": [ {{"NAME": "pic", "PATH": "two.png", "WRAP": "clamp",
                 "FILTER": "nearest", "VFLIP": {vflip}}} ] }}"#
        );
        let mut scene = folder(&json, shader)?;
        scene.dir = dir.clone();
        let Some(px) = render_folder(Api::DesktopCore33, Options::default(), &scene, 1, |_| {})?
        else {
            return Ok(());
        };
        assert!(
            px[0] == expected[0] && px[2] == expected[1],
            "vflip={vflip}: near the top of uv the picture's top row is red when flipped \
             upright and blue when not; got {px:?}"
        );
    }
    Ok(())
}

#[test]
fn finishing_a_scene_decodes_no_picture_on_the_render_thread() -> Result<()> {
    // G-10: the pictures are read and decoded on a worker from `begin` on;
    // `finish` only uploads. The counter is per thread, so a decode here
    // would show.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("off-thread-images");
    std::fs::create_dir_all(&dir)?;
    let mut picture = image::RgbaImage::new(64, 64);
    picture.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    picture.save(dir.join("big.png"))?;
    let json = r#"{ "IMAGES": [ {"NAME": "pic", "PATH": "big.png"} ] }"#;
    let shader = "vec4 renderMain() { return vec4(texture(pic, vec2(0.5)).rgb, 1.0); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut scene = folder(json, shader)?;
        scene.dir = dir.clone();
        let before = strobe_gfx::assets::decodes_on_this_thread();
        let pending = ScenePlayer::begin(gl, &caps, &scene, [32, 18], Options::default(), &[])?;
        let started = std::time::Instant::now();
        while !pending.ready(gl) {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(60),
                "{api:?}: the build never became ready"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let mut player = pending.finish(gl, &caps)?;
        assert_eq!(
            strobe_gfx::assets::decodes_on_this_thread(),
            before,
            "{api:?}: the render thread decoded nothing"
        );
        assert!(
            player.take_asset_problems().is_empty(),
            "{api:?}: the picture loaded on the worker all the same"
        );
        // Built in steps with the pictures looked after before each, as a
        // host behind a show does: not decoded again here once the player
        // has them (D1177).
        let mut pending = ScenePlayer::begin(gl, &caps, &scene, [32, 18], Options::default(), &[])?;
        let started = std::time::Instant::now();
        while !pending.ready(gl)
            || !pending.stage_pictures(gl, 1 << 20)
            || !pending.advance(gl, &caps, Some(Duration::ZERO))?
        {
            anyhow::ensure!(started.elapsed().as_secs() < 60, "{api:?}: never built");
        }
        pending.finish(gl, &caps)?;
        assert_eq!(
            strobe_gfx::assets::decodes_on_this_thread(),
            before,
            "{api:?}: nor in steps"
        );
    }
    Ok(())
}

#[test]
fn a_picture_goes_up_in_bands_and_looks_as_if_it_went_up_whole() -> Result<()> {
    // G-10: `stage_pictures` sends at most a budget of rows a call; the
    // result is the picture that one upload makes.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("banded-images");
    std::fs::create_dir_all(&dir)?;
    let mut picture = image::RgbaImage::new(64, 64);
    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        *pixel = image::Rgba([(x * 4) as u8, (y * 4) as u8, 90, 255]);
    }
    picture.save(dir.join("ramp.png"))?;
    let json = r#"{ "IMAGES": [ {"NAME": "pic", "PATH": "ramp.png", "FILTER": "mipmap"} ] }"#;
    let shader = "vec4 renderMain() { return vec4(texture(pic, _uv).rgb, 1.0); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut scene = folder(json, shader)?;
        scene.dir = dir.clone();
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let audio = vec![0.0; SCALARS.len()];
        let mut frames = Vec::new();
        for budget in [usize::MAX, 64 * 4 * 5] {
            let mut pending =
                ScenePlayer::begin(gl, &caps, &scene, [32, 18], Options::default(), &[])?;
            let started = std::time::Instant::now();
            while !pending.ready(gl) {
                assert!(
                    started.elapsed() < std::time::Duration::from_secs(60),
                    "{api:?}: the build never became ready"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let mut calls = 0;
            while !pending.stage_pictures(gl, budget) {
                calls += 1;
                assert!(calls < 100, "{api:?}: staging never finished");
            }
            if budget == usize::MAX {
                assert_eq!(calls, 0, "{api:?}: an unbounded budget takes one call");
            } else {
                assert!(
                    calls >= 10,
                    "{api:?}: 64 rows at 5 a call take several calls"
                );
            }
            let mut player = pending.finish(gl, &caps)?;
            assert!(
                player.take_asset_problems().is_empty(),
                "{api:?}: the picture loaded"
            );
            player.render(&FrameInputs {
                time: 0.0,
                frame: 0,
                mouse: Mouse::default(),
                audio: &audio,
                controls: &controls,
                transitions: &[],
            });
            frames.push(player.read_output());
        }
        assert_eq!(gl.error(), None, "{api:?}: no GL error");
        assert!(
            frames.first() == frames.last(),
            "{api:?}: the banded upload makes the same picture"
        );
    }
    Ok(())
}

#[test]
fn a_staged_picture_carries_its_whole_mip_chain() -> Result<()> {
    // G-10: the levels are cut on the decoding thread and sent in bands, with
    // no `glGenerateMipmap`; the smallest levels hold the picture's average.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("staged-mips");
    std::fs::create_dir_all(&dir)?;
    let mut picture = image::RgbaImage::new(64, 32);
    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        *pixel = image::Rgba([(x * 4) as u8, (y * 8) as u8, 90, 255]);
    }
    picture.save(dir.join("ramp.png"))?;
    let json = r#"{ "IMAGES": [ {"NAME": "pic", "PATH": "ramp.png", "FILTER": "mipmap"} ] }"#;
    // Level 5 of a 64x32 picture is 2x1; level 6 is 1x1.
    let shader = "vec4 renderMain() { return vec4(texelFetch(pic, ivec2(0, 0), 6).rgb, 1.0); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut scene = folder(json, shader)?;
        scene.dir = dir.clone();
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let audio = vec![0.0; SCALARS.len()];
        let mut pending = ScenePlayer::begin(gl, &caps, &scene, [8, 8], Options::default(), &[])?;
        let started = std::time::Instant::now();
        while !pending.ready(gl) {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(60),
                "{api:?}: the build never became ready"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        while !pending.stage_pictures(gl, 64 * 4 * 3) {}
        let mut player = pending.finish(gl, &caps)?;
        assert!(
            player.take_asset_problems().is_empty(),
            "{api:?}: the picture loaded"
        );
        player.render(&FrameInputs {
            time: 0.0,
            frame: 0,
            mouse: Mouse::default(),
            audio: &audio,
            controls: &controls,
            transitions: &[],
        });
        let frame = player.read_output();
        let texel = |channel: usize| i32::from(frame.get(channel).copied().unwrap_or(0));
        // The mean of x * 4 for x in 0..64 is 126 and of y * 8 for y in 0..32 is 124.
        assert!(
            (texel(0) - 126).abs() <= 2 && (texel(1) - 124).abs() <= 2 && texel(2) == 90,
            "{api:?}: the 1x1 level is the picture's average, got {} {} {}",
            texel(0),
            texel(1),
            texel(2)
        );
        assert_eq!(gl.error(), None, "{api:?}: no GL error");
    }
    Ok(())
}

#[test]
fn restarting_frees_the_old_targets_and_keeps_none_of_them() -> Result<()> {
    // C-16: the old targets go before the new are made; nothing is left
    // behind either way, and the player still draws.
    let json = r#"{ "PASSES": [ {"TARGET": "a", "FLOAT": true}, {"TARGET": "b"} ] }"#;
    let shader = "vec4 renderMain() { return texture(a, _uv) + texture(b, _uv); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        let held = gl.live_objects();
        player.restart()?;
        assert_eq!(gl.live_objects(), held, "{api:?}: a restart leaks nothing");
        player.reallocate([48, 27])?;
        assert_eq!(
            gl.live_objects(),
            held,
            "{api:?}: a reallocate leaks nothing"
        );
        assert_eq!(player.render_size(), [48, 27], "{api:?}: the new size");
        assert_eq!(gl.error(), None, "{api:?}: no GL error");
    }
    Ok(())
}

#[test]
fn a_float_pass_on_a_driver_without_float_rendering_is_a_warning() -> Result<()> {
    // G-09: the pass falls to 8-bit, and the scene's problems say so.
    let json = r#"{ "PASSES": [ {"TARGET": "sim", "FLOAT": true} ] }"#;
    let shader = "vec4 renderMain() { return texture(sim, _uv); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let mut caps = Caps::from_info(gl.info());
        caps.float_render = false;
        let scene = folder(json, shader)?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        let problems = player.take_asset_problems();
        assert!(
            problems
                .iter()
                .any(|p| p.asset.contains("sim") && p.message.contains("floating-point")),
            "{api:?}: a FLOAT pass without float rendering is warned about: {problems:?}"
        );
        let mut healthy = Caps::from_info(gl.info());
        healthy.float_render = true;
        let mut ok = ScenePlayer::new(gl, &healthy, &scene, [32, 18], Options::default())?;
        assert!(
            ok.take_asset_problems().is_empty(),
            "{api:?}: no warning where floats render"
        );
    }
    Ok(())
}

#[test]
fn reallocating_makes_each_target_once_where_resize_then_restart_made_them_twice() -> Result<()> {
    // G-12: the recovery path's allocation count, by the trace's texture events.
    let json = r#"{ "PASSES": [ {"TARGET": "a", "FLOAT": true}, {"TARGET": "b"} ] }"#;
    let shader = "vec4 renderMain() { return texture(a, _uv) + texture(b, _uv); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        let count = |events: Vec<Event>| {
            events
                .iter()
                .filter(|event| matches!(event, Event::Texture { .. }))
                .count()
        };
        gl.trace_capture();
        player.resize([64, 36])?;
        player.restart()?;
        let twice = count(gl.trace_take());
        gl.trace_capture();
        player.reallocate([32, 18])?;
        let once = count(gl.trace_take());
        assert!(once > 0, "{api:?}: targets were allocated");
        assert_eq!(
            once * 2,
            twice,
            "{api:?}: one allocation where there were two ({once} vs {twice})"
        );
        assert_eq!(gl.error(), None, "{api:?}: no GL error");
    }
    Ok(())
}

#[test]
fn too_many_passes_or_too_much_fixed_target_memory_is_a_load_error_naming_it() -> Result<()> {
    // C-16: two huge float double-buffered passes, and a hundred passes.
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let mut caps = Caps::from_info(gl.info());
        caps.info.max_texture_size = 16384;
        let json = r#"{ "PASSES": [
            {"TARGET": "one", "WIDTH": 16384, "HEIGHT": 16384, "FLOAT": true, "FULL_PRECISION": true, "DOUBLE_BUFFER": true},
            {"TARGET": "two", "WIDTH": 16384, "HEIGHT": 16384, "FLOAT": true, "FULL_PRECISION": true, "DOUBLE_BUFFER": true} ] }"#;
        let scene = folder(json, "vec4 renderMain() { return texture(one, _uv); }")?;
        let error = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(
            error.contains("one") && error.contains("MiB"),
            "{api:?}: the error names the pass and the budget: `{error}`"
        );
        let passes: Vec<String> = (0..100)
            .map(|i| format!(r#"{{"TARGET": "p{i}"}}"#))
            .collect();
        let json = format!(r#"{{ "PASSES": [ {} ] }}"#, passes.join(", "));
        let scene = folder(&json, "vec4 renderMain() { return texture(p0, _uv); }")?;
        let error = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(
            error.contains("101 passes"),
            "{api:?}: the error counts the passes: `{error}`"
        );
    }
    Ok(())
}

#[test]
fn the_shadertoy_audio_texture_is_512_by_2_and_resampled_from_the_spectrum() -> Result<()> {
    // Row 0 (v = 0.25) is the spectrum, row 1 (v = 0.75) the waveform;
    // blue reports the texture's width through textureSize.
    let shader = "vec4 renderMain() {\n\
        vec4 spec = texture(strobe_ShadertoyAudio, vec2(0.5, 0.25));\n\
        vec4 wave = texture(strobe_ShadertoyAudio, vec2(0.5, 0.75));\n\
        float wide = float(textureSize(strobe_ShadertoyAudio, 0).x) / 512.0;\n\
        return vec4(spec.r, wave.r, wide * 0.5, 1.0); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder("{}", shader)?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let audio = vec![0.0; SCALARS.len()];
        let mut player = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        let centre = |player: &mut ScenePlayer| -> Result<[u8; 3]> {
            player.render(&FrameInputs {
                time: 0.0,
                frame: 0,
                mouse: Mouse::default(),
                audio: &audio,
                controls: &controls,
                transitions: &[],
            });
            let pixels = player.read_output();
            let offset = (9 * 32 + 16) * 4;
            let px = pixels
                .get(offset..offset + 3)
                .ok_or_else(|| anyhow!("readback too short"))?;
            Ok([px[0], px[1], px[2]])
        };
        // Before any upload: a dark spectrum and a centred waveform.
        let silent = centre(&mut player)?;
        assert!(
            silent[0] == 0 && near(silent[1], 128) && near(silent[2], 128),
            "{api:?}: silence is zero spectrum, waveform at 0.5, 512 wide; got {silent:?}"
        );
        // 256 texels whose raw spectrum is 0.75 and whose waveform is 0.25.
        let texels = vec![[0.75, 0.0, 0.0, 0.25]; 256];
        player.upload_audio(&AudioTextures {
            spectrum: &texels,
            level_trail: &texels,
            shadertoy: None,
        });
        let live = centre(&mut player)?;
        // (0.75 * 80 - 6.0206) / 70 = 0.771 -> 197 of 255.
        assert!(
            near(live[0], 197) && near(live[1], 64) && near(live[2], 128),
            "{api:?}: resampled spectrum 197, waveform 64; got {live:?}"
        );
        // Browser-matched bytes are uploaded as given, not resampled: row 0
        // all 40, row 1 all 200.
        let exact: Vec<u8> = [vec![40_u8; 512], vec![200_u8; 512]].concat();
        player.upload_audio(&AudioTextures {
            spectrum: &texels,
            level_trail: &texels,
            shadertoy: Some(&exact),
        });
        let direct = centre(&mut player)?;
        assert!(
            near(direct[0], 40) && near(direct[1], 200) && near(direct[2], 128),
            "{api:?}: exact bytes pass through untouched; got {direct:?}"
        );
        // A wrong-sized slice is ignored and the resampled path is used.
        player.upload_audio(&AudioTextures {
            spectrum: &texels,
            level_trail: &texels,
            shadertoy: Some(&exact[..100]),
        });
        let fallback = centre(&mut player)?;
        assert!(
            near(fallback[0], 197) && near(fallback[1], 64),
            "{api:?}: a wrong-sized slice falls back to resampling; got {fallback:?}"
        );
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

#[test]
fn a_healthy_context_reports_no_reset_and_a_lost_one_is_never_asked() -> Result<()> {
    for api in [Api::DesktopCore33, Api::Gles30] {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        assert!(!gl.is_lost(), "{api:?}: a new context is not lost");
        let status = gl.reset_status();
        assert!(
            !status.is_reset(),
            "{api:?}: a fresh context has not been reset, got {status}"
        );
        let clone = gl.clone();
        gl.mark_lost();
        assert!(clone.is_lost(), "{api:?}: the flag is shared by clones");
        assert_eq!(
            clone.reset_status(),
            strobe_gfx::gl::ResetStatus::Unknown,
            "{api:?}: a lost context is reported without calling the driver"
        );
        // Dropping an object on a lost context skips the delete (a smoke
        // test: the skip itself cannot be observed from outside, but the
        // drop must be harmless and leave no GL error behind).
        let texture = gl
            .texture_2d(
                4,
                4,
                strobe_gfx::gl::Format::Rgba8,
                strobe_gfx::gl::Sampling::LINEAR_CLAMP,
                None,
            )
            .map_err(|e| anyhow!("{api:?}: texture: {e}"))?;
        drop(texture);
        let error = gl.error();
        assert!(error.is_none(), "{api:?}: unexpected GL error {error:?}");
    }
    Ok(())
}

#[test]
fn dropping_the_context_marks_it_lost_for_what_outlives_it() -> Result<()> {
    for api in [Api::DesktopCore33, Api::Gles30] {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl().clone();
        let texture = gl
            .texture_2d(
                4,
                4,
                strobe_gfx::gl::Format::Rgba8,
                strobe_gfx::gl::Sampling::LINEAR_CLAMP,
                None,
            )
            .map_err(|e| anyhow!("{api:?}: texture: {e}"))?;
        drop(headless);
        assert!(
            gl.is_lost(),
            "{api:?}: a texture outliving its context must not delete itself into a destroyed one"
        );
        // Skips the delete; with the flag unset this called into a context
        // that no longer existed.
        drop(texture);
    }
    Ok(())
}

#[test]
fn a_size_whose_byte_count_overflows_is_refused_not_wrapped() -> Result<()> {
    use strobe_gfx::gl::{Format, Sampling};
    // 2^30 x 2^30 RGBA32F is 2^64 bytes, which wraps to 0: an empty slice
    // used to pass the length check (or panic on the overflow in a debug
    // build) for an upload that reads far more than it was given.
    const SIDE: i32 = 1 << 30;
    for api in [Api::DesktopCore33, Api::Gles30] {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let made = gl.texture_2d(
            SIDE,
            SIDE,
            Format::Rgba32f,
            Sampling::LINEAR_CLAMP,
            Some(&[]),
        );
        assert!(made.is_err(), "{api:?}: a 2D upload of 0 bytes for 2^64");
        let made = gl.texture_1d(i32::MAX, Format::Rgba32f, Some(&[]));
        assert!(made.is_err(), "{api:?}: a 1D upload of 0 bytes");
    }
    Ok(())
}

#[test]
fn a_side_past_the_texture_limit_is_refused_before_the_driver_sees_it() -> Result<()> {
    use strobe_gfx::gl::{Format, Sampling};
    for api in [Api::DesktopCore33, Api::Gles30] {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let limit = gl.info().max_texture_size;
        // Just past the limit, GL answers GL_INVALID_VALUE and the texture
        // came back as if made, with no storage behind it.
        let past = gl.texture_2d(limit + 1, 16, Format::Rgba8, Sampling::LINEAR_CLAMP, None);
        assert!(past.is_err(), "{api:?}: {} wide, limit {limit}", limit + 1);
        assert_eq!(gl.error(), None, "{api:?}: refused without a GL call");
        // Mesa aborts the whole process (stack smashing) for a side of 2^30.
        let wide = gl.texture_2d(1 << 30, 1, Format::Rgba8, Sampling::LINEAR_CLAMP, None);
        assert!(wide.is_err(), "{api:?}: 2^30 wide");
        let line = gl.texture_1d(1 << 30, Format::Rgba8, None);
        assert!(line.is_err(), "{api:?}: a 1D texture 2^30 wide");
        let fits = gl.texture_2d(limit, 1, Format::Rgba8, Sampling::LINEAR_CLAMP, None);
        assert!(fits.is_ok(), "{api:?}: the limit itself is allowed");
    }
    Ok(())
}

// ---- textureFinalPass: the asynchronous readback ---------------------------------

/// One 64x36 pixel of the readback, or `None` when it has not arrived.
fn readback_pixel(player: &ScenePlayer, x: usize, y: usize) -> Option<[u8; 3]> {
    let pixels = player.final_pass_pixels()?;
    let offset = (y * 64 + x) * 3;
    let px = pixels.get(offset..offset + 3)?;
    Some([px[0], px[1], px[2]])
}

/// Renders frame `frame` of `player` with a silent room.
fn render_frame(player: &mut ScenePlayer, controls: &ControlBank, frame: u64) {
    let audio = vec![0.0; SCALARS.len()];
    player.render(&FrameInputs {
        time: frame as f32 / 60.0,
        frame,
        mouse: Mouse::default(),
        audio: &audio,
        controls,
        transitions: &[],
    });
}

#[test]
fn the_final_pass_readback_arrives_two_frames_late_and_is_black_before() -> Result<()> {
    // Red encodes the frame number, so the age of what arrives is readable.
    let shader = "vec4 renderMain() { return vec4(FRAMECOUNT / 32.0, 0.25, 0.5, 1.0); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder("{}", shader)?;
        let controls = ControlBank::new(Vec::new())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [320, 180], Options::default())?;
        assert!(
            player.final_pass_pixels().is_none(),
            "{api:?}: off by default, nothing to read"
        );
        player.enable_final_pass_readback()?;
        for frame in 0..10_u64 {
            render_frame(&mut player, &controls, frame);
            // The test waits for the GPU so every fence has signalled: it
            // pins the *documented* latency. The player itself never does.
            gl.finish();
            let latest = readback_pixel(&player, 5, 5);
            if frame < 2 {
                assert!(
                    latest.is_none(),
                    "{api:?}: frame {frame}: the ring has not filled, so the script reads black"
                );
                continue;
            }
            let px = latest.ok_or_else(|| anyhow!("{api:?}: frame {frame}: nothing arrived"))?;
            let expected = ((frame - 2) as f32 / 32.0 * 255.0).round() as u8;
            assert!(
                near(px[0], expected) && near(px[1], 64) && near(px[2], 128),
                "{api:?}: after frame {frame} the readback shows frame {}: want red {expected}, got {px:?}",
                frame - 2
            );
        }
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
        assert_eq!(
            player.final_pass_dropped(),
            0,
            "{api:?}: nothing was dropped"
        );
    }
    Ok(())
}

#[test]
fn the_downsample_keeps_the_pictures_orientation_and_average() -> Result<()> {
    // Red rises up the picture, green rises to the right.
    let shader = "vec4 renderMain() { return vec4(_uv.y, _uv.x, 0.0, 1.0); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder("{}", shader)?;
        let controls = ControlBank::new(Vec::new())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [640, 360], Options::default())?;
        player.enable_final_pass_readback()?;
        for frame in 0..4_u64 {
            render_frame(&mut player, &controls, frame);
            gl.finish();
        }
        let pixel = |x, y| readback_pixel(&player, x, y).ok_or_else(|| anyhow!("{api:?}: no data"));
        let (bottom_left, top_right, middle) = (pixel(0, 0)?, pixel(63, 35)?, pixel(32, 18)?);
        // Row 0 is the bottom (rows run bottom-up, like _uv), and each texel
        // is the average of its block, so it sits at (index + 0.5) / size.
        let within =
            |actual: u8, expected: f32| (f32::from(actual) - expected * 255.0).abs() <= 5.0;
        assert!(
            within(bottom_left[0], 0.5 / 36.0) && within(bottom_left[1], 0.5 / 64.0),
            "{api:?}: bottom-left is dark in both channels; got {bottom_left:?}"
        );
        assert!(
            within(top_right[0], 35.5 / 36.0) && within(top_right[1], 63.5 / 64.0),
            "{api:?}: top-right is bright in both channels; got {top_right:?}"
        );
        assert!(
            within(middle[0], 18.5 / 36.0) && within(middle[1], 32.5 / 64.0),
            "{api:?}: the middle is the mean; got {middle:?}"
        );
    }
    Ok(())
}

#[test]
fn a_fence_made_after_a_frame_signals_with_no_swap_and_no_finish() -> Result<()> {
    // The T480 left the work before a fence unsubmitted until the next swap
    // (D1125): `Gl::fence` flushes on the context that made it, so polling
    // alone is enough, however many frames go by.
    let shader = "vec4 renderMain() { return vec4(1.0, 0.0, 0.0, 1.0); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder("{}", shader)?;
        let controls = ControlBank::new(Vec::new())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [16, 16], Options::default())?;
        render_frame(&mut player, &controls, 0);
        let fence = gl.fence().map_err(anyhow::Error::msg)?;
        let started = std::time::Instant::now();
        let mut signalled = false;
        while started.elapsed() < std::time::Duration::from_secs(5) {
            if gl.fence_status(&fence) == strobe_gfx::gl::FenceStatus::Signaled {
                signalled = true;
                break;
            }
        }
        assert!(
            signalled,
            "{api:?}: the fence never signalled by polling alone"
        );
    }
    Ok(())
}

#[test]
fn a_busy_gpu_costs_freshness_never_a_stall_and_the_ring_recovers() -> Result<()> {
    let shader = "vec4 renderMain() { return vec4(FRAMECOUNT / 64.0, 0.0, 0.0, 1.0); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder("{}", shader)?;
        let controls = ControlBank::new(Vec::new())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [64, 36], Options::default())?;
        player.enable_final_pass_readback()?;
        // No gl.finish(): fences signal whenever the driver gets there. The
        // picture may be older than two frames but never newer, never
        // garbage, and it never goes backwards.
        let mut newest_seen = 0_i32;
        for frame in 0..40_u64 {
            render_frame(&mut player, &controls, frame);
            if let Some(px) = readback_pixel(&player, 0, 0) {
                let shown = (f32::from(px[0]) / 255.0 * 64.0).round() as i32;
                assert!(
                    shown <= frame as i32 - 2,
                    "{api:?}: frame {frame} shows frame {shown}, newer than the ring allows"
                );
                assert!(
                    shown >= newest_seen,
                    "{api:?}: the picture went backwards ({shown} after {newest_seen})"
                );
                newest_seen = shown;
            }
        }
        gl.finish();
        for frame in 40..44_u64 {
            render_frame(&mut player, &controls, frame);
            gl.finish();
        }
        let px = readback_pixel(&player, 0, 0).ok_or_else(|| anyhow!("{api:?}: never arrived"))?;
        let shown = (f32::from(px[0]) / 255.0 * 64.0).round() as i32;
        assert_eq!(
            shown, 41,
            "{api:?}: once the GPU catches up it is two frames old again"
        );
    }
    Ok(())
}

#[test]
fn resizing_restarts_the_readback_from_black() -> Result<()> {
    let shader = "vec4 renderMain() { return vec4(0.5, 0.5, 0.5, 1.0); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder("{}", shader)?;
        let controls = ControlBank::new(Vec::new())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [128, 72], Options::default())?;
        player.enable_final_pass_readback()?;
        for frame in 0..4_u64 {
            render_frame(&mut player, &controls, frame);
            gl.finish();
        }
        assert!(
            readback_pixel(&player, 1, 1).is_some(),
            "{api:?}: data before resize"
        );
        player.resize([200, 100])?;
        assert!(
            player.final_pass_pixels().is_none(),
            "{api:?}: a resize drops the old picture"
        );
        for frame in 4..8_u64 {
            render_frame(&mut player, &controls, frame);
            gl.finish();
        }
        let px = readback_pixel(&player, 1, 1)
            .ok_or_else(|| anyhow!("{api:?}: no data after resize"))?;
        assert!(
            near(px[0], 128) && near(px[1], 128),
            "{api:?}: the new size reads back too; got {px:?}"
        );
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

#[test]
fn a_lost_context_makes_the_readback_inert_and_its_drops_harmless() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder("{}", "vec4 renderMain() { return vec4(1.0); }")?;
        let controls = ControlBank::new(Vec::new())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [64, 36], Options::default())?;
        player.enable_final_pass_readback()?;
        render_frame(&mut player, &controls, 0);
        gl.mark_lost();
        // With the flag set, no GL call may be made for the ring's buffers
        // and fences: dropping the player frees nothing and touches no GL.
        // Every delete is counted where it is made, so the count tells.
        let held = gl.live_objects();
        assert!(held > 0, "{api:?}: the player holds GL objects");
        drop(player);
        assert_eq!(
            gl.live_objects(),
            held,
            "{api:?}: a drop called into a lost context"
        );
    }
    Ok(())
}

/// A frame counter that must survive resizes (D287): a 1x1 double-buffered
/// float pass that adds 1 per frame, a `$WIDTH` pass that records its own
/// width, and a final pass that shows both. Red is the count over 50 and
/// green is the `$WIDTH` pass's width over 255. The counter is a literal
/// size (absolute, D194), so no resize changes its size.
const COUNTER_JSON: &str = r#"{ "WIDTH": 64, "HEIGHT": 36,
    "PASSES": [
        {"TARGET": "count", "DOUBLE_BUFFER": true, "WIDTH": 1, "HEIGHT": 1,
         "FLOAT": true, "FULL_PRECISION": true, "FILTER": "nearest"},
        {"TARGET": "wide", "WIDTH": "$WIDTH", "HEIGHT": "$HEIGHT", "FILTER": "nearest"} ] }"#;

const COUNTER_SHADER: &str = "vec4 renderMain() {\n\
    if (PASSINDEX == 0) { return texture(count, vec2(0.5)) + vec4(1.0, 0.0, 0.0, 0.0); }\n\
    if (PASSINDEX == 1) { return vec4(RENDERSIZE.x / 255.0, 0.0, 0.0, 1.0); }\n\
    return vec4(texture(count, vec2(0.5)).r / 50.0, texture(wide, vec2(0.5)).r, 0.0, 1.0); }";

/// The centre pixel of the player's output.
fn centre_pixel(player: &ScenePlayer) -> Result<[u8; 4]> {
    let [width, height] = player.render_size();
    let pixels = player.read_output();
    let offset = ((height as usize / 2) * width as usize + width as usize / 2) * 4;
    let px = pixels
        .get(offset..offset + 4)
        .ok_or_else(|| anyhow!("readback too short"))?;
    Ok([px[0], px[1], px[2], px[3]])
}

/// What the counter scene shows after `count` frames: the count scaled to
/// 8 bits, as the final pass writes it.
fn counter_byte(count: u32) -> u8 {
    (count as f32 / 50.0 * 255.0).round() as u8
}

#[test]
fn a_resize_keeps_the_passes_whose_size_it_does_not_change() -> Result<()> {
    for api in BOTH {
        for keeping in [false, true] {
            let Some(headless) = context(api)? else {
                continue;
            };
            let gl = headless.gl();
            let caps = Caps::from_info(gl.info());
            let scene = folder(COUNTER_JSON, COUNTER_SHADER)?;
            let controls = ControlBank::new(scene.def.controls.clone())?;
            let label = format!("{api:?} keeping={keeping}");
            let mut player = ScenePlayer::new(gl, &caps, &scene, [64, 36], Options::default())?;
            // An odd count leaves the second of the two buffers current, so
            // a resize that reset which one is current shows too.
            let mut frame = 0_u64;
            let mut counted = 0_u32;
            for _ in 0..5 {
                render_frame(&mut player, &controls, frame);
                frame += 1;
                counted += 1;
            }
            let px = centre_pixel(&player)?;
            assert!(
                px[0].abs_diff(counter_byte(counted)) <= 1 && px[1] == 64,
                "{label}: before any resize expected count {counted} and width 64, got {px:?}"
            );
            // Resize down, up and down again, as the adaptive probe does,
            // with a frame between each.
            for (size, width) in [([32, 18], 32_u8), ([64, 36], 64), ([48, 27], 48)] {
                if keeping {
                    player.resize_keeping(size)?;
                } else {
                    player.resize(size)?;
                }
                render_frame(&mut player, &controls, frame);
                frame += 1;
                counted += 1;
                let px = centre_pixel(&player)?;
                assert_eq!(player.render_size(), size, "{label}: resized to {size:?}");
                assert!(
                    px[0].abs_diff(counter_byte(counted)) <= 1,
                    "{label}: after resizing to {size:?} the counter should read {counted} \
                     (byte {}), not restart; got {px:?}",
                    counter_byte(counted)
                );
                assert_eq!(
                    px[1], width,
                    "{label}: the $WIDTH pass follows the resize to {size:?}; got {px:?}"
                );
            }
            // Asking for the size it already has changes nothing either.
            player.resize([48, 27])?;
            render_frame(&mut player, &controls, frame);
            counted += 1;
            let px = centre_pixel(&player)?;
            assert!(
                px[0].abs_diff(counter_byte(counted)) <= 1,
                "{label}: a no-op resize keeps counting; got {px:?}"
            );
            if let Some(code) = gl.error() {
                return Err(anyhow!("{label}: GL error 0x{code:x}"));
            }
        }
    }
    Ok(())
}

/// The counter of [`COUNTER_JSON`], read this time by the `$WIDTH` pass,
/// which the final pass shows: red is the count over 50.
const READ_COUNTER_SHADER: &str = "vec4 renderMain() {\n\
    if (PASSINDEX == 0) { return texture(count, vec2(0.5)) + vec4(1.0, 0.0, 0.0, 0.0); }\n\
    if (PASSINDEX == 1) { return vec4(texture(count, vec2(0.5)).r / 50.0, 0.0, 0.0, 1.0); }\n\
    return vec4(texture(wide, vec2(0.5)).rgb, 1.0); }";

#[test]
fn a_resize_restarts_an_unchanged_pass_that_a_restarted_pass_reads() -> Result<()> {
    // The `$WIDTH` pass restarts from black and reads the counter, so the
    // counter restarts with it (D287), as a Shadertoy buffer's `iFrame`
    // clock must (D91). `resize_keeping` restarts nothing, so it keeps it.
    for api in BOTH {
        for keeping in [false, true] {
            let Some(headless) = context(api)? else {
                continue;
            };
            let gl = headless.gl();
            let caps = Caps::from_info(gl.info());
            let scene = folder(COUNTER_JSON, READ_COUNTER_SHADER)?;
            let controls = ControlBank::new(scene.def.controls.clone())?;
            let label = format!("{api:?} keeping={keeping}");
            let mut player = ScenePlayer::new(gl, &caps, &scene, [64, 36], Options::default())?;
            for frame in 0..5 {
                render_frame(&mut player, &controls, frame);
            }
            if keeping {
                player.resize_keeping([32, 18])?;
            } else {
                player.resize([32, 18])?;
            }
            render_frame(&mut player, &controls, 5);
            let expected = counter_byte(if keeping { 6 } else { 1 });
            let px = centre_pixel(&player)?;
            assert!(
                px[0].abs_diff(expected) <= 1,
                "{label}: the counter the $WIDTH pass reads should show byte {expected}; got {px:?}"
            );
            if let Some(code) = gl.error() {
                return Err(anyhow!("{label}: GL error 0x{code:x}"));
            }
        }
    }
    Ok(())
}

#[test]
fn restart_clears_every_pass_a_resize_would_keep() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(COUNTER_JSON, COUNTER_SHADER)?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [64, 36], Options::default())?;
        for frame in 0..5 {
            render_frame(&mut player, &controls, frame);
        }
        player.restart()?;
        render_frame(&mut player, &controls, 0);
        let px = centre_pixel(&player)?;
        assert!(
            px[0].abs_diff(counter_byte(1)) <= 1 && px[1] == 64,
            "{api:?}: after a restart the literal-size counter starts again at 1; got {px:?}"
        );
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

#[test]
fn a_parked_player_whose_targets_were_released_plays_again_from_black() -> Result<()> {
    // A prerendered library scene (D542): drawn, parked at 1x1 with every
    // target let go (the literal-size counter's too), then sized for the
    // output and restarted. It must draw as a fresh load would.
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(COUNTER_JSON, COUNTER_SHADER)?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [1, 1], Options::default())?;
        for frame in 0..5 {
            render_frame(&mut player, &controls, frame);
        }
        player.release_targets();
        player.resize([64, 36])?;
        player.restart()?;
        render_frame(&mut player, &controls, 0);
        let px = centre_pixel(&player)?;
        assert!(
            px[0].abs_diff(counter_byte(1)) <= 1 && px[1] == 64,
            "{api:?}: the revived counter starts again at 1; got {px:?}"
        );
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

#[test]
fn a_one_byte_texture_whose_rows_are_not_four_bytes_uploads_tightly_packed() -> Result<()> {
    // `texture_2d` and `upload` take tightly packed rows. GL's default
    // unpack alignment is 4, so without setting it a 3-texel R8 row is read
    // as 4 bytes: the second row starts one byte late and its last texel
    // comes from past the end of the slice. The player's own silent 1x2
    // Shadertoy audio texture is such a case.
    use strobe_gfx::gl::{Format, Sampling, Texture};
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let red = |texture: &Texture| -> Result<Vec<u8>> {
            let fbo = gl
                .framebuffer(texture)
                .map_err(|e| anyhow!("{api:?}: framebuffer: {e}"))?;
            let pixels = gl.read_rgba8(&fbo, 3, 2);
            Ok(pixels.as_chunks::<4>().0.iter().map(|px| px[0]).collect())
        };
        let texture = gl
            .texture_2d(
                3,
                2,
                Format::R8,
                Sampling::LINEAR_CLAMP,
                Some(&[10, 20, 30, 40, 50, 60]),
            )
            .map_err(|e| anyhow!("{api:?}: texture: {e}"))?;
        let allocated = red(&texture)?;
        assert_eq!(
            allocated,
            vec![10, 20, 30, 40, 50, 60],
            "{api:?}: the allocation reads its rows tightly packed"
        );
        gl.upload(&texture, &[70, 80, 90, 100, 110, 120])
            .map_err(|e| anyhow!("{api:?}: upload: {e}"))?;
        let uploaded = red(&texture)?;
        assert_eq!(
            uploaded,
            vec![70, 80, 90, 100, 110, 120],
            "{api:?}: an upload reads its rows tightly packed"
        );
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

/// D296: offscreen rendering never depends on the window's drawable.
///
/// On AMD's native WGL a hidden window's context rendered black above about
/// 160x90. A driver can only behave differently from llvmpipe here if the
/// renderer lets the default framebuffer (0, the window's drawable) into the
/// picture, so the invariant is that it does not: from `ScenePlayer::new`
/// through every frame and the read-back, no clear, draw or blit lands in
/// framebuffer 0 and no read-back comes from it, and each draw's viewport is
/// its own target's size, including a literal pass larger than the output
/// (the shape of the `neon_city` scene). Presenting to a window is the one
/// operation that does touch the default framebuffer; the last assertion
/// checks the trace sees it, so the invariant is not vacuously true.
#[test]
fn offscreen_rendering_never_touches_the_default_framebuffer() -> Result<()> {
    const OUTPUT: [i32; 2] = [64, 36];
    const BIG: [i32; 2] = [128, 72];
    let json = r#"{ "PASSES": [
        {"TARGET": "big", "WIDTH": 128, "HEIGHT": 72},
        {"TARGET": "trail", "DOUBLE_BUFFER": true}
    ] }"#;
    let shader = "vec4 renderMain() {\n\
                      if (PASSINDEX == 0) { return vec4(0.0, 1.0, 0.0, 1.0); }\n\
                      if (PASSINDEX == 1) { return texture(trail, _uv) * 0.5 + vec4(0.25, 0.0, 0.0, 0.0); }\n\
                      return texture(big, _uv) + texture(trail, _uv);\n\
                  }\n";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        gl.trace_capture();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let audio = vec![0.0; SCALARS.len()];
        let mut player = ScenePlayer::new(gl, &caps, &scene, OUTPUT, Options::default())?;
        for frame in 0..3_u64 {
            player.render(&FrameInputs {
                time: frame as f32 / 60.0,
                frame,
                mouse: Mouse::default(),
                audio: &audio,
                controls: &controls,
                transitions: &[],
            });
        }
        let pixels = player.read_output();
        assert_eq!(
            pixels.len(),
            (OUTPUT[0] * OUTPUT[1] * 4) as usize,
            "{api:?}: the read-back is the requested size"
        );
        let events = gl.trace_take();

        let strays: Vec<String> = events
            .iter()
            .filter(|event| event.touches_default_framebuffer())
            .map(ToString::to_string)
            .collect();
        assert!(
            strays.is_empty(),
            "{api:?}: offscreen work touched the default framebuffer: {strays:?}"
        );

        let draws: Vec<[i32; 2]> = events
            .iter()
            .filter_map(|event| match event {
                Event::Draw { viewport, .. } => Some(*viewport),
                Event::Bind { .. }
                | Event::Viewport { .. }
                | Event::Clear { .. }
                | Event::Blit { .. }
                | Event::ReadPixels { .. }
                | Event::Texture { .. } => None,
            })
            .collect();
        let expected: Vec<[i32; 2]> = (0..3).flat_map(|_| [BIG, OUTPUT, OUTPUT]).collect();
        assert_eq!(
            draws, expected,
            "{api:?}: three frames of three passes, each at its own target's size"
        );

        let reads: Vec<&Event> = events
            .iter()
            .filter(|event| matches!(event, Event::ReadPixels { .. }))
            .collect();
        assert!(
            matches!(
                reads.as_slice(),
                [Event::ReadPixels { read_fbo, size }] if *read_fbo != 0 && *size == OUTPUT
            ),
            "{api:?}: one read-back, from an FBO, at the output size: {reads:?}"
        );

        // The control: presenting is the one thing that draws to the window.
        gl.trace_capture();
        player.present(OUTPUT);
        let presented = gl.trace_take();
        assert!(
            presented.iter().any(Event::touches_default_framebuffer),
            "{api:?}: the trace must see present() write the default framebuffer: {presented:?}"
        );
    }
    Ok(())
}

/// D311: every context is primed when it is built (`gl::prime`), with one
/// draw into a 16x16 target, because the mini PC's AMD WGL driver drops
/// draws into targets over 16384 pixels until the context has drawn into a
/// small one. llvmpipe never had that bug, so this cannot show that the
/// prime fixes it (only the mini PC can, MINIPC.md Task M15). What it pins
/// is that the prime is clean: a new context looks untouched (nothing
/// bound, the GL default unpack alignment, no pending error), a second
/// prime lands and changes neither bindings nor viewport, and a 640x360
/// offscreen render afterwards, above the AMD threshold, is right.
#[test]
fn the_context_prime_leaves_the_state_clean() -> Result<()> {
    const SIZE: [i32; 2] = [640, 360];
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        assert_eq!(
            gl.bindings(),
            Bindings::FRESH,
            "{api:?}: a primed context must look like a fresh one"
        );
        assert_eq!(gl.error(), None, "{api:?}: the prime left a GL error");

        let viewport = gl.viewport_box();
        let primed = prime::run(gl).map_err(|e| anyhow!("{api:?}: prime: {e}"))?;
        assert!(
            primed.landed && primed.errors == 0,
            "{api:?}: the prime's own draw must land cleanly: {primed:?}"
        );
        assert_eq!(
            gl.bindings(),
            Bindings::FRESH,
            "{api:?}: the prime must unbind everything it bound"
        );
        assert_eq!(
            gl.viewport_box(),
            viewport,
            "{api:?}: the prime must put the viewport back"
        );

        let caps = Caps::from_info(gl.info());
        let scene = folder(
            "{}",
            "vec4 renderMain() { return vec4(0.0, 1.0, 0.0, 1.0); }",
        )?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let audio = vec![0.0; SCALARS.len()];
        let mut player = ScenePlayer::new(gl, &caps, &scene, SIZE, Options::default())?;
        player.render(&FrameInputs {
            time: 0.0,
            frame: 0,
            mouse: Mouse::default(),
            audio: &audio,
            controls: &controls,
            transitions: &[],
        });
        let pixels = player.read_output();
        assert_eq!(
            pixels.len(),
            (SIZE[0] * SIZE[1] * 4) as usize,
            "{api:?}: the read-back is the requested size"
        );
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|px| *px == [0, 255, 0, 255]),
            "{api:?}: every pixel of a 640x360 render after the prime is green"
        );
        assert_eq!(gl.error(), None, "{api:?}: GL error after the render");
    }
    Ok(())
}

/// Whether a control called `name`, at 0.5, reaches the red channel of a
/// scene that returns it: `false` when the scene does not compile or reads
/// something else under that name. Built around the loader's name check,
/// so that the names it refuses can be tried.
fn reaches_the_shader(headless: &Headless, name: &str) -> Result<bool> {
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let mut scene = folder(
        r#"{ "CONTROLS": [ {"NAME": "placeholder", "TYPE": "slider", "DEFAULT": 0.5} ] }"#,
        &format!("vec4 renderMain() {{ return vec4({name}, 0.0, 0.0, 1.0); }}"),
    )?;
    for control in &mut scene.def.controls {
        control.name = name.to_string();
    }
    let Ok(mut player) = ScenePlayer::new(gl, &caps, &scene, [8, 8], Options::default()) else {
        return Ok(false);
    };
    let controls = ControlBank::new(scene.def.controls.clone())?;
    let audio = vec![0.0; SCALARS.len()];
    player.render(&FrameInputs {
        time: 0.0,
        frame: 0,
        mouse: Mouse::default(),
        audio: &audio,
        controls: &controls,
        transitions: &[],
    });
    let pixels = player.read_output();
    Ok(pixels.first().is_some_and(|red| near(*red, 128)))
}

#[test]
fn every_reserved_glsl_word_fails_to_compile_as_a_control() -> Result<()> {
    // The loader refuses these names (`names::is_reserved`) so that the
    // error names the control instead of a line of generated code, or a
    // macro silently swallowing it. This is the evidence that none of them
    // could have worked, in either dialect.
    let types = [
        "vec2",
        "ivec3",
        "bvec4",
        "uvec2",
        "mat2",
        "mat4x3",
        "sampler1D",
        "sampler2DRect",
        "isamplerBuffer",
        "usampler2DMSArray",
        "sampler1DArrayShadow",
        "samplerCubeShadow",
    ];
    let mut refused: Vec<&str> = strobe_scene::names::KEYWORDS.to_vec();
    refused.extend(types);
    refused.extend(strobe_scene::names::library_names().iter().copied());
    refused.extend(["texture2D", "texture2DLod"]);
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        for name in &refused {
            assert!(
                strobe_scene::names::is_reserved(name),
                "`{name}` is refused by the loader"
            );
            assert!(
                !reaches_the_shader(&headless, name)?,
                "{api:?}: a control called `{name}` worked, so refusing it refuses a working scene"
            );
        }
        // Words only reserved for a future GLSL, and built-ins the library
        // never calls, are left to the driver: here, these work.
        let usable: &[&str] = match api {
            Api::Gles30 => &["distance", "sign", "noise", "color", "IMG_PIXEL"],
            Api::DesktopCore33 => &[
                "sample",
                "patch",
                "distance",
                "sign",
                "noise",
                "color",
                "IMG_PIXEL",
            ],
        };
        for name in usable {
            assert!(
                !strobe_scene::names::is_reserved(name),
                "`{name}` is not refused"
            );
            assert!(
                reaches_the_shader(&headless, name)?,
                "{api:?}: a control called `{name}` should work"
            );
        }
    }
    Ok(())
}

#[test]
fn a_comment_that_is_not_ascii_compiles() -> Result<()> {
    // The loader reads a file that is not UTF-8 with U+FFFD for each bad
    // byte (`load::read_text`), and real comments carry `©` and accents.
    // The compiler must take both, in both dialects.
    let shader = "// \u{a9} Ren\u{e9} \u{fffd}\n\
                  /* \u{fffd} */ vec4 renderMain() { return vec4(1.0, 0.0, 0.0, 1.0); }";
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), "{}", shader, 1)? else {
            continue;
        };
        assert_eq!(px[0], 255, "{api:?}: rendered");
    }
    Ok(())
}

#[test]
fn a_literal_pass_larger_than_the_texture_limit_is_a_load_error_naming_it() -> Result<()> {
    // A literal size is absolute pixels (D194), so it cannot follow the
    // output down. GL refuses the texture and the framebuffer is then
    // incomplete, which says nothing about which pass or why.
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let limit = caps.info.max_texture_size;
        if limit >= 100_000 {
            continue;
        }
        let json = r#"{ "PASSES": [ {"TARGET": "huge", "WIDTH": 100000, "HEIGHT": 4} ] }"#;
        let scene = folder(json, "vec4 renderMain() { return texture(huge, _uv); }")?;
        let error = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(
            error.contains("huge")
                && error.contains("100000")
                && error.contains(&limit.to_string()),
            "{api:?}: the error names the pass, its size and the limit: `{error}`"
        );
        assert_eq!(gl.error(), None, "{api:?}: and no GL error is left behind");
    }
    Ok(())
}

#[test]
fn a_relative_pass_past_the_texture_limit_is_clamped_to_it() -> Result<()> {
    // `$WIDTH*4` at a render size half the limit wide asks for twice the
    // limit. The render size itself is clamped to the limit by the host; a
    // relative pass follows it (D11) and is clamped the same way.
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let limit = caps.info.max_texture_size;
        let json = r#"{ "PASSES": [ {"TARGET": "wide", "WIDTH": "$WIDTH*4", "HEIGHT": "$HEIGHT",
                        "FILTER": "nearest"} ] }"#;
        let shader = format!(
            "vec4 renderMain() {{\n\
             if (PASSINDEX == 0) {{ return vec4(RENDERSIZE.x / {limit}.0, RENDERSIZE.y / 255.0, 0.0, 1.0); }}\n\
             return vec4(texture(wide, vec2(0.5)).rg, 0.0, 1.0); }}"
        );
        let scene = folder(json, &shader)?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [limit / 2, 4], Options::default())?;
        render_frame(&mut player, &controls, 0);
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
        let pixels = player.read_output();
        let px = pixels
            .get(0..4)
            .ok_or_else(|| anyhow!("readback too short"))?;
        assert_eq!(
            [px[0], px[1]],
            [255, 4],
            "{api:?}: the pass is the limit wide (x4 would be twice it) and the output's height tall"
        );
    }
    Ok(())
}

#[test]
fn a_global_array_reads_the_globals_it_is_made_from() -> Result<()> {
    // A global with an initializer is assigned at the top of `main` (D293),
    // and an array stays where it is, so the array was made from globals that
    // had no value yet: zeros on Mesa, whatever was there elsewhere.
    let shader = r#"
        float base = 0.25;
        float twice = base * 2.0;
        float steps[3] = float[3](base, twice, twice * 2.0);
        float across = _uv.x;
        vec4 renderMain() { return vec4(steps[0], steps[1], steps[2] * step(0.0, across), 1.0); }"#;
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let scene = folder("{}", shader)?;
    let controls = ControlBank::new(scene.def.controls.clone())?;
    let mut player = ScenePlayer::new(gl, &caps, &scene, [4, 4], Options::default())?;
    render_frame(&mut player, &controls, 0);
    let pixels = player.read_output();
    let px = pixels.get(..3).unwrap_or_default();
    assert!(
        px.iter()
            .zip([64, 128, 255])
            .all(|(a, e)| a.abs_diff(e) <= 1),
        "a quarter, a half and one, got {px:?}"
    );
    Ok(())
}

#[test]
fn only_the_samplers_a_pass_reads_take_texture_units() -> Result<()> {
    // Units were reserved for every declared image, read or not, so with
    // enough images the one read got a unit past the driver's last, and its
    // sampler was never set: GL errors, and the wrong picture. 300 is past
    // llvmpipe's unit numbers; a GPU's (16 to 32 a stage) run out far sooner.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("many-images");
    std::fs::create_dir_all(&dir)?;
    let mut red = image::RgbaImage::new(1, 1);
    red.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    red.save(dir.join("red.png"))?;
    let mut images: Vec<String> = (0..300)
        .map(|i| format!(r#"{{"NAME": "unused{i}", "PATH": "missing{i}.png"}}"#))
        .collect();
    images.push(r#"{"NAME": "last", "PATH": "red.png"}"#.to_string());
    let json = format!(r#"{{ "IMAGES": [ {} ] }}"#, images.join(", "));
    let shader = "vec4 renderMain() { return vec4(texture(last, vec2(0.5)).rgb, 1.0); }";
    for api in BOTH {
        let mut scene = folder(&json, shader)?;
        scene.dir = dir.clone();
        let Some(px) = render_folder(api, Options::default(), &scene, 1, |_| {})? else {
            continue;
        };
        assert_eq!(
            [px[0], px[1], px[2]],
            [255, 0, 0],
            "{api:?}: the one image read is the one shown"
        );
    }
    Ok(())
}

#[test]
fn a_pass_reading_more_textures_than_the_gpu_allows_fails_to_load() -> Result<()> {
    // The driver refuses this at link time, or the player does, by the count
    // `Caps` holds; either way the scene does not load with samplers unset.
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let count = caps.info.max_texture_units + 4;
        let images: Vec<String> = (0..count)
            .map(|i| format!(r#"{{"NAME": "pic{i}", "PATH": "missing{i}.png"}}"#))
            .collect();
        let json = format!(r#"{{ "IMAGES": [ {} ] }}"#, images.join(", "));
        let sum: Vec<String> = (0..count)
            .map(|i| format!("texture(pic{i}, _uv)"))
            .collect();
        let shader = format!("vec4 renderMain() {{ return {}; }}", sum.join(" + "));
        let scene = folder(&json, &shader)?;
        let loaded = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default());
        assert!(
            loaded.is_err(),
            "{api:?}: {count} textures in one pass, past its {} units, must not load",
            caps.info.max_texture_units
        );
        assert_eq!(gl.error(), None, "{api:?}: and no GL error is left behind");
    }
    Ok(())
}

// ---- Sharing: the share stage (D573) ----------------------------------------------

/// BT.709 limited-range UYVY of one pixel pair, as `strobe_output::pixel`
/// computes it: the reference the GPU packing must match.
fn uyvy_pair(a: [u8; 3], b: [u8; 3]) -> [u8; 4] {
    let luma = |[r, g, b]: [f32; 3]| 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let f = |p: [u8; 3]| p.map(f32::from);
    let y = |p: [u8; 3]| (16.0 + luma(f(p)) * 219.0 / 255.0).round() as u8;
    let m = [0, 1, 2].map(|i| (f32::from(a[i]) + f32::from(b[i])) / 2.0);
    let ym = luma(m);
    let cb = (128.0 + (m[2] - ym) * 224.0 / 255.0 / 1.8556).round() as u8;
    let cr = (128.0 + (m[0] - ym) * 224.0 / 255.0 / 1.5748).round() as u8;
    [cb, y(a), cr, y(b)]
}

#[test]
fn the_share_stage_packs_uyvy_top_row_first_and_blacks_out() -> Result<()> {
    use strobe_gfx::share::{ShareStage, Want};
    for api in [Api::DesktopCore33, Api::Gles30] {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        // A 4x2 picture, uploaded bottom row first as GL stores it: the top
        // row is red then green, the bottom row blue then white.
        let (red, green, blue, white) = ([255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]);
        let mut pixels = Vec::new();
        for rgb in [blue, blue, white, white, red, red, green, green] {
            pixels.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
        let source = gl
            .texture_2d(
                4,
                2,
                strobe_gfx::gl::Format::Rgba8,
                strobe_gfx::gl::Sampling::LINEAR_CLAMP,
                Some(&pixels),
            )
            .map_err(|e| anyhow!("{api:?}: texture: {e}"))?;
        let mut stage = ShareStage::new(gl, &caps).map_err(|e| anyhow!("{api:?}: stage: {e}"))?;
        let want = Want {
            size: None,
            black: false,
            texture: true,
            pixels: true,
            tag: 0,
            stamp: 0,
        };
        let mut packed = None;
        for _ in 0..30 {
            let shared = stage
                .prepare(&source, want)
                .map_err(|e| anyhow!("{api:?}: prepare: {e}"))?;
            assert_eq!(
                shared.map(|t| (t.width, t.height)),
                Some((4, 2)),
                "{api:?}: at its own size the picture's texture is shared as it is"
            );
            gl.finish();
            if let Some((data, size)) = stage.take_pixels() {
                packed = Some((data.to_vec(), size));
                break;
            }
        }
        let Some((data, size)) = packed else {
            return Err(anyhow!("{api:?}: no UYVY frame arrived in 30 frames"));
        };
        assert_eq!(size, [4, 2], "{api:?}: the picture's size");
        let expected: Vec<u8> = [
            uyvy_pair(red, red),
            uyvy_pair(green, green),
            uyvy_pair(blue, blue),
            uyvy_pair(white, white),
        ]
        .concat();
        assert_eq!(
            data.len(),
            expected.len(),
            "{api:?}: four bytes a pixel pair"
        );
        for (at, (got, want)) in data.iter().zip(&expected).enumerate() {
            assert!(
                got.abs_diff(*want) <= 1,
                "{api:?}: byte {at} is {got}, BT.709 says {want} (top row first)"
            );
        }

        let black = Want {
            size: Some([6, 4]),
            black: true,
            ..want
        };
        let shared = stage
            .prepare(&source, black)
            .map_err(|e| anyhow!("{api:?}: prepare black: {e}"))?;
        assert_eq!(
            shared.map(|t| (t.width, t.height)),
            Some((6, 4)),
            "{api:?}: a fixed size is shared at that size"
        );
        let error = gl.error();
        assert!(error.is_none(), "{api:?}: unexpected GL error {error:?}");
    }
    Ok(())
}

#[test]
fn a_script_uniform_left_out_of_a_frame_falls_to_zero() -> Result<()> {
    let json = r#"{ "CONTROLS": [] }"#;
    let shader = "vec4 renderMain() { return vec4(glow, 0.0, 0.0, 1.0); }";
    let extras = [("glow".to_string(), strobe_scene::assemble::ExtraType::Float)];
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let audio = vec![0.0; SCALARS.len()];
        let mut player =
            ScenePlayer::with_extras(gl, &caps, &scene, [32, 18], Options::default(), &extras)?;
        let mut red = Vec::new();
        for (frame, values) in [&[[1.0, 0.0, 0.0, 0.0]][..], &[][..]].iter().enumerate() {
            player.set_script_uniforms(values);
            player.render(&FrameInputs {
                time: frame as f32 / 60.0,
                frame: frame as u64,
                mouse: Mouse::default(),
                audio: &audio,
                controls: &controls,
                transitions: &[],
            });
            let pixels = player.read_output();
            let offset = (9 * 32 + 16) * 4;
            red.push(
                pixels
                    .get(offset)
                    .copied()
                    .ok_or_else(|| anyhow!("readback too short"))?,
            );
        }
        assert!(
            near(red[0], 255) && near(red[1], 0),
            "{api:?}: the set value reaches the shader, and an unset one is zero, not the last value; got {red:?}"
        );
    }
    Ok(())
}

#[test]
fn a_texture_serial_never_repeats_even_when_gl_reuses_a_name() -> Result<()> {
    let Some(headless) = context(Api::Gles30)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let make = || {
        gl.texture_2d(
            4,
            4,
            strobe_gfx::gl::Format::Rgba8,
            strobe_gfx::gl::Sampling::LINEAR_CLAMP,
            None,
        )
    };
    let first = make().map_err(|e| anyhow!("{e}"))?;
    let (name, serial) = (first.raw(), first.serial());
    drop(first);
    let second = make().map_err(|e| anyhow!("{e}"))?;
    assert_ne!(
        serial,
        second.serial(),
        "a new texture is not the dead one, even if GL gave it name {name:?} again"
    );
    Ok(())
}

#[test]
fn two_names_for_one_buffer_read_it_with_their_own_wrap() -> Result<()> {
    // The buffer holds a horizontal ramp; each name samples it past the
    // right edge, where clamp, repeat and mirror give different answers
    // (I-15). One of them is the pass's own name, so the sampler objects
    // must not leak onto it.
    let json = r#"{ "PASSES": [ {
        "TARGET": "buf", "FLOAT": false, "WRAP": "mirror", "FILTER": "nearest",
        "ALIASES": [ {"NAME": "bufClamp", "WRAP": "clamp"},
                     {"NAME": "bufRepeat", "WRAP": "repeat"} ] } ] }"#;
    let shader = r#"
        vec4 renderMain() {
            if (PASSINDEX == 0) { return vec4(_uv.x, 0.0, 0.0, 1.0); }
            vec2 p = vec2(1.25, 0.5);
            return vec4(texture(bufClamp, p).r, texture(bufRepeat, p).r, texture(buf, p).r, 1.0);
        }"#;
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), json, shader, 2)? else {
            continue;
        };
        let near_by = |actual: u8, expected: u8| actual.abs_diff(expected) <= 8;
        assert!(
            near_by(px[0], 251),
            "{api:?}: clamp reads the last texel, got {px:?}"
        );
        assert!(near_by(px[1], 68), "{api:?}: repeat reads 0.25, got {px:?}");
        assert!(
            near_by(px[2], 195),
            "{api:?}: the buffer's own name still mirrors to 0.75, got {px:?}"
        );
    }
    Ok(())
}

#[test]
fn a_scene_with_sampler_aliases_asks_the_driver_nothing_while_it_plays() -> Result<()> {
    let json = r#"{ "PASSES": [ {
        "TARGET": "buf", "ALIASES": [ {"NAME": "bufClamp", "WRAP": "clamp"} ] } ] }"#;
    let shader = r#"
        vec4 renderMain() {
            if (PASSINDEX == 0) { return vec4(_uv, 0.5, 1.0); }
            return texture(bufClamp, _uv * 1.5) + texture(buf, _uv);
        }"#;
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        let loaded = gl.state_queries();
        for frame in 0..10_u64 {
            render_frame(&mut player, &controls, frame);
        }
        assert_eq!(
            gl.state_queries(),
            loaded,
            "{api:?}: binding sampler objects asks the driver nothing"
        );
        assert_eq!(gl.error(), None, "{api:?}: no GL error");
    }
    Ok(())
}

#[test]
fn a_recovery_creates_each_target_once_not_twice() -> Result<()> {
    // G-12: the app's `revive()` used to `resize` (which makes and clears the
    // targets) and then `restart` (which makes them all again), at the moment
    // the GPU is least healthy. `reallocate` makes each once: the same number
    // of framebuffers as building the scene afresh at that size.
    let json = r#"{ "PASSES": [ {"TARGET": "buf"}, {"TARGET": "acc", "DOUBLE_BUFFER": true} ] }"#;
    let shader = r#"
        vec4 renderMain() {
            if (PASSINDEX == 0) { return vec4(TIME, 0.5, 0.75, 1.0); }
            if (PASSINDEX == 1) { return texture(acc, _uv) * 0.5 + texture(buf, _uv) * 0.5; }
            return vec4(texture(acc, _uv).rgb, 1.0);
        }"#;
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let size = [96, 54];

        // What one full allocation at `size` costs: a player built there.
        let before = gl.framebuffers_created();
        let mut fresh = ScenePlayer::new(gl, &caps, &scene, size, Options::default())?;
        let once = gl.framebuffers_created() - before;
        assert!(once > 0, "{api:?}: building a player creates framebuffers");

        // The old recovery: resize, then restart.
        let mut old_way = ScenePlayer::new(gl, &caps, &scene, [64, 36], Options::default())?;
        let before = gl.framebuffers_created();
        old_way.resize(size)?;
        old_way.restart()?;
        let twice = gl.framebuffers_created() - before;

        // The new one.
        let mut new_way = ScenePlayer::new(gl, &caps, &scene, [64, 36], Options::default())?;
        let before = gl.framebuffers_created();
        new_way.reallocate(size)?;
        let reallocated = gl.framebuffers_created() - before;

        assert_eq!(
            reallocated, once,
            "{api:?}: a recovery makes each target once, as a fresh player does"
        );
        assert!(
            twice > reallocated,
            "{api:?}: resize then restart made {twice} framebuffers, more than the {reallocated} of reallocate"
        );
        // It still draws, at the new size.
        assert_eq!(new_way.render_size(), size, "{api:?}: resized");
        for frame in 0..3_u64 {
            render_frame(&mut new_way, &controls, frame);
            render_frame(&mut fresh, &controls, frame);
        }
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

#[test]
fn a_blocking_driver_does_its_link_inside_begin_and_renders_the_same() -> Result<()> {
    // G-15, D994: with parallel compile off (as on the T480's native
    // driver) a scene is ready the moment `begin` returns, so the host's
    // frame budget is spent on that one call and never on a later poll.
    for api in BOTH {
        let Some(mut headless) = context(api)? else {
            continue;
        };
        headless.gl_mut().force_blocking_compile();
        let gl = headless.gl();
        assert!(!gl.compiles_in_parallel(), "{api:?}: forced to block");
        let caps = Caps::from_info(gl.info());
        let scene = folder(
            "{}",
            "vec4 renderMain() { return vec4(0.25, 0.5, 0.75, 1.0); }",
        )?;
        let pending = ScenePlayer::begin(gl, &caps, &scene, [32, 18], Options::default(), &[])?;
        assert!(pending.ready(gl), "{api:?}: linked inside begin");
        let mut player = pending.finish(gl, &caps)?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        let audio = vec![0.0; SCALARS.len()];
        player.render(&FrameInputs {
            time: 0.0,
            frame: 0,
            mouse: Mouse::default(),
            audio: &audio,
            controls: &controls,
            transitions: &[],
        });
        let pixels = player.read_output();
        let px = pixels
            .get((9 * 32 + 16) * 4..(9 * 32 + 16) * 4 + 3)
            .ok_or_else(|| anyhow!("readback too short"))?;
        assert!(
            near(px[0], 64) && near(px[1], 128) && near(px[2], 191),
            "{api:?}: got {px:?}"
        );
    }
    Ok(())
}

/// One frame through `render` or `render_probe`.
fn render_one(player: &mut ScenePlayer, controls: &ControlBank, frame: u64, probe: bool) {
    let audio = vec![0.0; SCALARS.len()];
    let inputs = FrameInputs {
        time: frame as f32 / 60.0,
        frame,
        mouse: Mouse::default(),
        audio: &audio,
        controls,
        transitions: &[],
    };
    if probe {
        player.render_probe(&inputs);
    } else {
        player.render(&inputs);
    }
}

#[test]
fn a_probe_frame_shades_one_pixel_and_leaves_the_scissor_off() -> Result<()> {
    // D1097: a scene primed behind a show draws one pixel per pass, whatever
    // the size of its passes, and the next draw is not clipped.
    let json = r#"{ "PASSES": [ {"TARGET": "big", "WIDTH": 64, "HEIGHT": 64, "FLOAT": true} ] }"#;
    let shader = "vec4 renderMain() {\n\
                      if (PASSINDEX == 0) { return vec4(1.0); }\n\
                      return vec4(texture(big, _uv).rgb * 0.0 + 1.0, 1.0);\n\
                  }\n";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(Vec::new())?;
        let lit = |pixels: &[u8]| {
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px.iter().take(3).any(|c| *c != 0))
                .count()
        };
        let mut player = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        render_one(&mut player, &controls, 0, true);
        assert_eq!(
            lit(&player.read_output()),
            1,
            "{api:?}: a probe frame shades the one pixel"
        );
        assert!(
            !gl.scissor_enabled(),
            "{api:?}: the scissor test is off again"
        );
        let mut player = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        render_one(&mut player, &controls, 0, false);
        assert_eq!(
            lit(&player.read_output()),
            32 * 18,
            "{api:?}: an ordinary frame shades every pixel"
        );
    }
    Ok(())
}

#[test]
fn a_scene_primed_with_a_probe_frame_then_released_starts_like_a_fresh_one() -> Result<()> {
    // D1097: the parked session is released after its prime, and its buffers
    // are rebuilt black when it is shown. A fixed-size, double-buffered pass
    // that accumulates must then match a fresh load frame for frame.
    let json = r#"{ "PASSES": [
        {"TARGET": "acc", "WIDTH": 4, "HEIGHT": 4, "FLOAT": true, "DOUBLE_BUFFER": true}
    ] }"#;
    let shader = "vec4 renderMain() {\n\
                      if (PASSINDEX == 0) { return texture(acc, _uv) + vec4(0.125); }\n\
                      return vec4(texture(acc, _uv).rgb, 1.0);\n\
                  }\n";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(Vec::new())?;
        let mut fresh = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        let mut primed = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        render_one(&mut primed, &controls, 0, true);
        primed.release_targets();
        primed.restart()?;
        for frame in 0..3 {
            render_one(&mut fresh, &controls, frame, false);
            render_one(&mut primed, &controls, frame, false);
            assert_eq!(
                fresh.read_output(),
                primed.read_output(),
                "{api:?}: frame {frame} of a primed scene is a fresh scene's"
            );
        }
    }
    Ok(())
}

#[test]
fn a_build_in_steps_makes_the_same_player_one_unit_at_a_time() -> Result<()> {
    // D1117: a host behind a playing scene advances the build with a budget
    // so no frame waits for all of it; each program and each pass's targets
    // is a step, and the picture is the one a single `finish` makes.
    let json = r#"{ "PASSES": [
        {"TARGET": "a", "WIDTH": 8, "HEIGHT": 8, "FLOAT": true},
        {"TARGET": "b", "DOUBLE_BUFFER": true}
    ] }"#;
    let shader = "vec4 renderMain() {\n\
                      if (PASSINDEX == 0) { return vec4(0.25); }\n\
                      if (PASSINDEX == 1) { return texture(b, _uv) + vec4(0.125); }\n\
                      return vec4(texture(b, _uv).rgb + texture(a, _uv).rgb, 1.0);\n\
                  }\n";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(Vec::new())?;
        let mut whole = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        let mut pending = ScenePlayer::begin(gl, &caps, &scene, [32, 18], Options::default(), &[])?;
        let mut steps = 0;
        while !pending.advance(gl, &caps, Some(std::time::Duration::ZERO))? {
            steps += 1;
            anyhow::ensure!(steps < 100, "{api:?}: the build never finished");
        }
        // Three programs, the setup, then three passes' targets.
        assert!(
            steps >= 6,
            "{api:?}: a zero budget runs one unit per call, got {steps} calls"
        );
        let mut stepped = pending.finish(gl, &caps)?;
        for frame in 0..3 {
            render_one(&mut whole, &controls, frame, false);
            render_one(&mut stepped, &controls, frame, false);
            assert_eq!(
                whole.read_output(),
                stepped.read_output(),
                "{api:?}: frame {frame} of a stepped build is the whole build's"
            );
        }
        // Dropped half-way, it frees what it made and leaves the context
        // clean.
        let mut half = ScenePlayer::begin(gl, &caps, &scene, [32, 18], Options::default(), &[])?;
        for _ in 0..5 {
            half.advance(gl, &caps, Some(std::time::Duration::ZERO))?;
        }
        drop(half);
        assert_eq!(gl.error(), None, "{api:?}: no GL error");
    }
    Ok(())
}

#[test]
fn a_deferred_hand_over_with_fragments_made_ahead_builds_the_same_player() -> Result<()> {
    // D1123: the passes' text is made once (and may be made on a worker),
    // each program is looked up and handed over a few a frame by `resolve`,
    // and the scene that results draws what a whole build draws.
    let json = r#"{ "PASSES": [
        {"TARGET": "a", "WIDTH": 8, "HEIGHT": 8},
        {"TARGET": "b", "DOUBLE_BUFFER": true}
    ] }"#;
    let shader = "vec4 renderMain() {\n\
                      if (PASSINDEX == 0) { return vec4(0.25); }\n\
                      if (PASSINDEX == 1) { return texture(b, _uv) + vec4(0.125); }\n\
                      return vec4(texture(b, _uv).rgb + texture(a, _uv).rgb, 1.0);\n\
                  }\n";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(Vec::new())?;
        let mut whole = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        let fragments = ScenePlayer::prepare_fragments(&scene, caps.dialect, &Options::default());
        assert_eq!(
            fragments.as_ref().map(Vec::len),
            Some(3),
            "{api:?}: one text per pass"
        );
        let mut pending = ScenePlayer::begin_with(
            gl,
            &caps,
            &scene,
            [32, 18],
            Options::default(),
            &[],
            strobe_gfx::Handover {
                fragments,
                binaries: None,
                deferred: true,
            },
        )?;
        assert!(
            !pending.ready(gl),
            "{api:?}: nothing is handed over until resolve says so"
        );
        // On a driver that compiles in parallel a program is linked on a
        // later call, once its compile is done (D1132), so this polls.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut calls = 0;
        while !pending.resolve(gl, Some(std::time::Duration::ZERO))? {
            calls += 1;
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "{api:?}: resolve never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(
            calls >= 2,
            "{api:?}: a zero budget hands over one program a call, got {calls}"
        );
        let mut resolved = pending.finish(gl, &caps)?;
        for frame in 0..3 {
            render_one(&mut whole, &controls, frame, false);
            render_one(&mut resolved, &controls, frame, false);
            assert_eq!(
                whole.read_output(),
                resolved.read_output(),
                "{api:?}: frame {frame} of a deferred build is the whole build's"
            );
        }
        // One budgeted call, then `finish` at once: whatever it left with the
        // driver compiling is linked without waiting for a poll (D1132).
        let mut half = ScenePlayer::begin_with(
            gl,
            &caps,
            &scene,
            [32, 18],
            Options::default(),
            &[],
            strobe_gfx::Handover {
                fragments: ScenePlayer::prepare_fragments(
                    &scene,
                    caps.dialect,
                    &Options::default(),
                ),
                binaries: None,
                deferred: true,
            },
        )?;
        let _ = half.resolve(gl, Some(std::time::Duration::ZERO))?;
        let mut half = half.finish(gl, &caps)?;
        let mut fresh = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        for frame in 0..3 {
            render_one(&mut fresh, &controls, frame, false);
            render_one(&mut half, &controls, frame, false);
            assert_eq!(
                fresh.read_output(),
                half.read_output(),
                "{api:?}: frame {frame} after one budgeted resolve and a finish is the whole build's"
            );
        }
        // Never resolved, the build still finishes: `advance` hands the
        // programs over together.
        let mut unresolved = ScenePlayer::begin_with(
            gl,
            &caps,
            &scene,
            [32, 18],
            Options::default(),
            &[],
            strobe_gfx::Handover {
                fragments: None,
                binaries: None,
                deferred: true,
            },
        )?
        .finish(gl, &caps)?;
        render_one(&mut unresolved, &controls, 0, false);
        assert_eq!(gl.error(), None, "{api:?}: no GL error");
    }
    Ok(())
}

#[test]
fn a_mipmapped_target_starts_with_every_level_zero_without_generating_them() -> Result<()> {
    // D1118: a new mip-mapped target gets zero levels allocated, not
    // generated from its cleared base (which cost 34 to 46 ms for 1920x1080
    // on the T480). The first frame reads its own previous level 3, so any
    // level that was not zero shows in the picture: 0 + 0.25 is 64 of 255.
    let json = r#"{ "PASSES": [
        {"TARGET": "m", "WIDTH": 64, "HEIGHT": 64, "FILTER": "mipmap", "DOUBLE_BUFFER": true}
    ] }"#;
    let shader = "vec4 renderMain() {\n\
                      if (PASSINDEX == 0) { return textureLod(m, _uv, 3.0) + vec4(0.25); }\n\
                      return vec4(texture(m, _uv).rgb, 1.0);\n\
                  }\n";
    for api in BOTH {
        let Some(px) = render_center(api, Options::default(), json, shader, 1)? else {
            continue;
        };
        assert!(
            near(px[0], 64) && near(px[1], 64) && near(px[2], 64),
            "{api:?}: the first frame reads zero from every level, got {px:?}"
        );
    }
    Ok(())
}

#[test]
fn a_probe_built_scene_holds_one_texel_targets_and_is_a_fresh_scene_once_reallocated() -> Result<()>
{
    // D1119: behind a show the prerender builds every target one texel, primes
    // the programs, and lets them go; showing the scene rebuilds them at
    // their real sizes (a literal-size pass at its own) and from black.
    let json = r#"{ "PASSES": [
        {"TARGET": "grid", "WIDTH": 64, "HEIGHT": 48, "FLOAT": true, "DOUBLE_BUFFER": true},
        {"TARGET": "mips", "FILTER": "mipmap"},
        {"TARGET": "plain"}
    ] }"#;
    let shader = "vec4 renderMain() {\n\
                      if (PASSINDEX == 0) { return texture(grid, _uv) + vec4(0.125); }\n\
                      if (PASSINDEX == 1) { return vec4(0.25); }\n\
                      if (PASSINDEX == 2) { return vec4(0.5); }\n\
                      return vec4(texture(grid, _uv).r, texture(mips, _uv).r, texture(plain, _uv).r, 1.0);\n\
                  }\n";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(Vec::new())?;
        let mut fresh = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        let mut pending = ScenePlayer::begin(gl, &caps, &scene, [1, 1], Options::default(), &[])?;
        pending.probe_sizes();
        pending.advance(gl, &caps, None)?;
        let mut parked = pending.finish(gl, &caps)?;
        assert_eq!(
            parked.target_sizes(),
            vec![Some([1, 1]); 3]
                .into_iter()
                .chain([None])
                .collect::<Vec<_>>(),
            "{api:?}: every buffer pass is one texel while it waits"
        );
        render_one(&mut parked, &controls, 0, true);
        parked.release_targets();
        parked.reallocate([32, 18])?;
        assert_eq!(
            parked.target_sizes(),
            fresh.target_sizes(),
            "{api:?}: the real sizes are back, the literal one at its own"
        );
        assert_eq!(
            parked.target_sizes().first(),
            Some(&Some([64, 48])),
            "{api:?}: a literal-size pass is not the output's size"
        );
        for frame in 0..3 {
            render_one(&mut fresh, &controls, frame, false);
            render_one(&mut parked, &controls, frame, false);
            assert_eq!(
                fresh.read_output(),
                parked.read_output(),
                "{api:?}: frame {frame} of a shown prepared scene is a fresh scene's"
            );
        }
    }
    Ok(())
}

#[test]
fn a_pinned_scene_prepared_behind_a_show_has_one_texel_finals_too() -> Result<()> {
    // D1119: a scene that fetches texels of a frame-sized pass is pinned to
    // that size (D280), so its final targets are 64x48 even parked at 1x1.
    // Prepared behind a show they are one texel as well, and showing the
    // scene rebuilds them at the pinned size.
    let json = r#"{ "WIDTH": 64, "HEIGHT": 48, "PASSES": [
        {"TARGET": "grid", "WIDTH": 64, "HEIGHT": 48}
    ] }"#;
    let shader = "vec4 renderMain() {\n\
                      if (PASSINDEX == 0) { return vec4(0.25); }\n\
                      return vec4(texelFetch(grid, ivec2(3, 3), 0).rgb, 1.0);\n\
                  }\n";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(Vec::new())?;
        let fresh = ScenePlayer::new(gl, &caps, &scene, [1, 1], Options::default())?;
        assert_eq!(
            fresh.read_output().len(),
            64 * 48 * 4,
            "{api:?}: the scene is pinned, so a fresh one parked at 1x1 is 64x48"
        );
        let mut pending = ScenePlayer::begin(gl, &caps, &scene, [1, 1], Options::default(), &[])?;
        pending.probe_sizes();
        pending.advance(gl, &caps, None)?;
        let mut parked = pending.finish(gl, &caps)?;
        assert_eq!(
            parked.read_output().len(),
            4,
            "{api:?}: its final targets are one texel while it waits"
        );
        render_one(&mut parked, &controls, 0, true);
        parked.release_targets();
        parked.reallocate([32, 18])?;
        assert_eq!(
            parked.read_output().len(),
            64 * 48 * 4,
            "{api:?}: shown, it is at its pinned size again"
        );
    }
    Ok(())
}

#[test]
fn a_scene_whose_targets_could_not_be_had_at_any_size_comes_back_when_they_can() -> Result<()> {
    // A rebuild frees the old targets first (C-16). When neither the new
    // size nor the old can then be had, the programs must outlive it: they
    // went with the targets, every later rebuild "worked" with no passes, and
    // the scene stayed black for good.
    let json =
        r#"{ "PASSES": [ {"TARGET": "buf"}, {"TARGET": "data", "WIDTH": 2, "HEIGHT": 2} ] }"#;
    let shader = r#"
        vec4 renderMain() {
            if (PASSINDEX == 0) { return vec4(1.0, 0.0, 0.0, 1.0); }
            if (PASSINDEX == 1) { return vec4(0.0, 1.0, 0.0, 1.0); }
            return vec4(texture(buf, _uv).r, texture(data, _uv).g, 0.0, 1.0);
        }"#;
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(scene.def.controls.clone())?;
        type Again = fn(&mut ScenePlayer) -> Result<(), strobe_gfx::PlayerError>;
        let ways: [(&str, Again); 5] = [
            ("restart", |p| p.restart()),
            ("reallocate", |p| p.reallocate([32, 18])),
            ("resize", |p| p.resize([32, 18])),
            ("resize to the same size", |p| p.resize([16, 9])),
            ("resize_keeping to the same size", |p| {
                p.resize_keeping([16, 9])
            }),
        ];
        for (way, again) in ways {
            let mut player = ScenePlayer::new(gl, &caps, &scene, [16, 9], Options::default())?;
            player.enable_final_pass_readback()?;
            gl.refuse_textures(true);
            assert!(
                player.reallocate([32, 18]).is_err(),
                "{api:?}: the card is full"
            );
            // Drawing what is left of it must be harmless.
            render_frame(&mut player, &controls, 0);
            assert!(again(&mut player).is_err(), "{api:?} {way}: still full");
            gl.refuse_textures(false);
            again(&mut player)?;
            render_frame(&mut player, &controls, 1);
            let pixels = player.read_output();
            assert_eq!(
                pixels.get(..4),
                Some(&[255, 255, 0, 255][..]),
                "{api:?} {way}: every pass draws again"
            );
            for frame in 2..12 {
                render_frame(&mut player, &controls, frame);
                gl.finish();
            }
            assert!(
                player.final_pass_pixels().is_some(),
                "{api:?} {way}: and the script's readback is back"
            );
            assert_eq!(gl.error(), None, "{api:?} {way}: no GL error");
        }
    }
    Ok(())
}

#[test]
fn oversized_relative_passes_share_the_budget_literal_ones_have() -> Result<()> {
    // `$WIDTH*32` over 256 pixels is 8192: under the driver's side limit, and
    // three such double-buffered passes are 1.5 GiB (D1158).
    let pass = |name: &str| {
        format!(
            r#"{{"TARGET": "{name}", "WIDTH": "$WIDTH*32", "HEIGHT": "$HEIGHT*32",
                "FLOAT": false, "DOUBLE_BUFFER": true}}"#
        )
    };
    let json = format!(
        r#"{{ "PASSES": [ {}, {}, {}, {{"TARGET": "small", "WIDTH": "$WIDTH/2", "HEIGHT": "$HEIGHT/2"}} ] }}"#,
        pass("a"),
        pass("b"),
        pass("c")
    );
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let scene = folder(&json, "vec4 renderMain() { return vec4(1.0); }")?;
    let player = ScenePlayer::new(gl, &caps, &scene, [256, 256], Options::default())?;
    let sizes: Vec<[i32; 2]> = player.target_sizes().into_iter().flatten().collect();
    let bytes: u64 = sizes
        .iter()
        .take(3)
        .map(|[w, h]| *w as u64 * *h as u64 * 4 * 2)
        .sum();
    assert!(bytes <= 1 << 30, "{sizes:?} take {} MiB", bytes >> 20);
    assert!(
        sizes.iter().take(3).all(|[w, h]| *w > 4096 && w == h),
        "shrunk to fit, no further, and in shape: {sizes:?}"
    );
    assert_eq!(
        sizes.get(3),
        Some(&[128, 128]),
        "an ordinary pass is as it was"
    );
    Ok(())
}

/// A stand-in for a driver that never reports a program's completion (D1164):
/// the build is not ready for ever, so it says when it is overdue, and only it
/// does.
#[test]
fn a_build_the_driver_never_finishes_is_overdue_and_the_next_one_is_not() -> Result<()> {
    let limit = std::time::Duration::from_millis(100);
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        gl.withhold_completion("vec4(0.123)", limit);
        for (shader, finishes) in [
            ("vec4 renderMain() { return vec4(0.123); }", false),
            ("vec4 renderMain() { return vec4(0.5); }", true),
        ] {
            let mut pending = ScenePlayer::begin_with(
                gl,
                &caps,
                &folder("{}", shader)?,
                [32, 18],
                Options::default(),
                &[],
                strobe_gfx::Handover {
                    deferred: true,
                    ..Default::default()
                },
            )?;
            let began = std::time::Instant::now();
            let mut overdue = false;
            while began.elapsed() < std::time::Duration::from_secs(20) && !overdue {
                if pending.resolve(gl, Some(std::time::Duration::ZERO))? && pending.ready(gl) {
                    break;
                }
                overdue = pending.overdue(gl);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert_eq!(overdue, !finishes, "{api:?}: {shader}");
            assert_eq!(pending.ready(gl), finishes, "{api:?}: {shader}");
            if overdue {
                assert!(began.elapsed() >= limit, "{api:?}: not before its time");
            }
        }
    }
    Ok(())
}

#[test]
fn a_frame_drawn_in_slices_is_the_frame_drawn_whole() -> Result<()> {
    // D1177: a thumbnail behind a show is drawn a slice of a pass at a time.
    // Feedback, a mip chain, derivatives and a data pass all have to come
    // out the same, whatever the slices and whatever is drawn in between.
    let json = r#"{ "PASSES": [
        {"TARGET": "acc", "WIDTH": 200, "HEIGHT": 120, "FLOAT": true, "DOUBLE_BUFFER": true},
        {"TARGET": "small", "WIDTH": 100, "HEIGHT": 60, "FILTER": "mipmap"},
        {"TARGET": "data", "WIDTH": 3, "HEIGHT": 1, "FLOAT": true}
    ] }"#;
    let shader = "vec4 renderMain() {\n\
                      if (PASSINDEX == 0) {\n\
                          vec3 c = vec3(_uv, fract(sin(dot(_xy, vec2(12.9, 78.2))) * 43758.5));\n\
                          return vec4(mix(c, texture(acc, _uv * 0.9 + 0.05).rgb, 0.7), 1.0);\n\
                      }\n\
                      if (PASSINDEX == 1) { return vec4(texture(acc, _uv).rgb + fwidth(_uv.x * 9.0), 1.0); }\n\
                      if (PASSINDEX == 2) { return vec4(TIME); }\n\
                      return vec4(textureLod(small, _uv, 3.0).rgb * 0.5\n\
                                  + texture(acc, _uv).rgb * 0.5 + texture(data, vec2(0.5)).rgb, 1.0);\n\
                  }\n";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(json, shader)?;
        let controls = ControlBank::new(Vec::new())?;
        let audio = vec![0.0; SCALARS.len()];
        let new = || ScenePlayer::new(gl, &caps, &scene, [64, 36], Options::default());
        let (mut whole, mut sliced, mut other) = (new()?, new()?, new()?);
        let mut pacer = Pacer::new(sliced.pass_count());
        // A thousandth of a millisecond at 1 ns a pixel: about 1000 pixels a
        // step, 40 steps a frame.
        let budget = Budget {
            gpu: Duration::from_micros(1),
            probe: 500,
            first: 700,
            share_probes: true,
        };
        for frame in 0..4 {
            render_one(&mut whole, &controls, frame, false);
            let before = sliced.read_output();
            let inputs = FrameInputs {
                time: frame as f32 / 60.0,
                frame,
                mouse: Mouse::default(),
                audio: &audio,
                controls: &controls,
                transitions: &[],
            };
            let mut steps = 1;
            loop {
                pacer.begin(budget);
                let queries = gl.state_queries();
                let done = sliced.render_slices(&inputs, &mut pacer);
                assert_eq!(
                    gl.state_queries(),
                    queries,
                    "{api:?}: asks the driver nothing"
                );
                assert!(
                    !gl.scissor_enabled(),
                    "{api:?}: the scissor test is off again"
                );
                pacer.took(Cost::Measured(Duration::from_micros(1)));
                if done {
                    break;
                }
                assert!(sliced.mid_frame(), "{api:?}: half way");
                assert_eq!(
                    sliced.read_output(),
                    before,
                    "{api:?}: it shows the last whole frame meanwhile"
                );
                // The show draws between two steps.
                render_one(&mut other, &controls, steps, false);
                steps += 1;
                anyhow::ensure!(steps < 10_000, "{api:?}: frame {frame} never ends");
            }
            assert!(steps > 10, "{api:?}: in {steps} steps");
            assert_eq!(
                sliced.read_output(),
                whole.read_output(),
                "{api:?}: frame {frame} is bit for bit the whole one"
            );
        }
        // A whole frame drops a half-drawn one.
        pacer.begin(budget);
        let inputs = FrameInputs {
            time: 0.0,
            frame: 4,
            mouse: Mouse::default(),
            audio: &audio,
            controls: &controls,
            transitions: &[],
        };
        assert!(!sliced.render_slices(&inputs, &mut pacer), "{api:?}: begun");
        sliced.restart()?;
        assert!(!sliced.mid_frame(), "{api:?}: new targets start over");
    }
    Ok(())
}

#[test]
fn a_step_is_timed_and_a_picture_read_without_waiting_for_the_gpu() -> Result<()> {
    // D1177: what a step cost comes back from a poll, and a picture taken
    // for the library is the one `read_output` waits for.
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder("{}", "vec4 renderMain() { return vec4(_uv, 0.25, 1.0); }")?;
        let controls = ControlBank::new(Vec::new())?;
        let mut player = ScenePlayer::new(gl, &caps, &scene, [32, 18], Options::default())?;
        let mut timer = SliceTimer::new(gl, &caps);
        assert!(
            timer.poll(std::time::Instant::now()).is_none(),
            "nothing yet"
        );
        for frame in 0..3 {
            timer.begin();
            render_one(&mut player, &controls, frame, false);
            timer.end(std::time::Instant::now());
            assert!(timer.waiting(), "{api:?}: until it is looked at");
            let began = std::time::Instant::now();
            while timer.poll(std::time::Instant::now()).is_none() {
                anyhow::ensure!(began.elapsed().as_secs() < 20, "{api:?}: never done");
                std::thread::yield_now();
            }
            assert!(!timer.waiting(), "{api:?}: done");
        }
        let read = player
            .start_reading_output()
            .map_err(|why| anyhow::anyhow!("{why}"))?;
        let began = std::time::Instant::now();
        let pixels = loop {
            if let Some(pixels) = read.poll() {
                break pixels.map_err(|why| anyhow::anyhow!("{why}"))?;
            }
            anyhow::ensure!(began.elapsed().as_secs() < 20, "{api:?}: never read");
            std::thread::yield_now();
        };
        assert_eq!(
            strobe_gfx::readback::upright(&pixels, 32),
            player.read_output(),
            "{api:?}: the same picture"
        );
    }
    Ok(())
}

// ============================================================================
// Module:       post (integration test)
// Description:  The output post stage against a real GLSL compiler: neutral
//               values reproduce the input bit for bit, and each control does
//               what it says on known colours, in both dialects.
//
// Dependencies: anyhow; strobe-gfx (headless context, post stage, gl)
// ============================================================================

//! Post-stage tests.
//!
//! A tiny texture of known colours stands in for a finished frame, so the
//! expected output is arithmetic. The methods and order are Synesthesia's
//! (R16, D578). Like `render.rs`, each test opens a
//! headless EGL context (Mesa llvmpipe on CI) and reports a skip when none
//! exists, unless `STROBE_REQUIRE_HEADLESS_GL` is set.

use anyhow::{Result, anyhow};
use strobe_gfx::gl::{Format, Gl, Sampling, Texture};
use strobe_gfx::{Api, Caps, Headless, Post};
use strobe_scene::meta::MetaValues;
use strobe_scene::palette::Ramp;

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

/// A texture whose pixel at (`x`, `y`), `y` counted from the top, is
/// `color(x, y)`.
fn source(gl: &Gl, size: [i32; 2], color: impl Fn(i32, i32) -> [u8; 4]) -> Result<Texture> {
    let mut bytes = Vec::new();
    for row in (0..size[1]).rev() {
        for x in 0..size[0] {
            bytes.extend_from_slice(&color(x, row));
        }
    }
    gl.texture_2d(
        size[0],
        size[1],
        Format::Rgba8,
        Sampling::LINEAR_CLAMP,
        Some(&bytes),
    )
    .map_err(|e| anyhow!(e))
}

/// A texture read back as RGBA8, top row first.
fn read(gl: &Gl, texture: &Texture) -> Result<Vec<u8>> {
    let fbo = gl.framebuffer(texture).map_err(|e| anyhow!(e))?;
    let (w, h) = (texture.width(), texture.height());
    let bottom_up = gl.read_rgba8(&fbo, w, h);
    let row = w as usize * 4;
    Ok(bottom_up
        .chunks_exact(row)
        .rev()
        .flatten()
        .copied()
        .collect())
}

fn pixel(pixels: &[u8], width: i32, x: i32, y: i32) -> Result<[u8; 4]> {
    let offset = ((y * width + x) * 4) as usize;
    let px = pixels
        .get(offset..offset + 4)
        .ok_or_else(|| anyhow!("readback too short"))?;
    Ok([px[0], px[1], px[2], px[3]])
}

fn near(actual: [u8; 4], expected: [u8; 4]) -> bool {
    actual
        .iter()
        .zip(&expected)
        .all(|(a, e)| a.abs_diff(*e) <= 2)
}

/// Runs the program on a 1x1 `color` and returns what comes out.
fn one_pixel(api: Api, color: [u8; 4], values: &MetaValues) -> Result<Option<[u8; 4]>> {
    let Some(headless) = context(api)? else {
        return Ok(None);
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let mut post = Post::new(gl, &caps, [1, 1])?;
    let src = source(gl, [1, 1], |_, _| color)?;
    post.render(&src, values)?;
    pixel(&post.read_output(), 1, 0, 0).map(Some)
}

fn with(f: impl FnOnce(&mut MetaValues)) -> MetaValues {
    let mut values = MetaValues::default();
    f(&mut values);
    values
}

#[test]
fn neutral_values_through_the_program_are_the_input_bit_for_bit() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let size = [37, 11];
        let mut post = Post::new(gl, &caps, size)?;
        // Every red level and a scattering of the others, with a varying
        // alpha: nothing a shader could round the same by luck.
        let src = source(gl, size, |x, y| {
            let n = (x + y * size[0]) as u32;
            [
                (n * 7 % 256) as u8,
                (n * 13 % 256) as u8,
                (255 - n * 5 % 256) as u8,
                (n * 3 % 256) as u8,
            ]
        })?;
        post.render(&src, &MetaValues::default())?;
        assert_eq!(
            post.read_output(),
            read(gl, &src)?,
            "{api:?}: a neutral pass must equal the input exactly"
        );
        assert!(
            !post.apply(&src, &MetaValues::default())?,
            "{api:?}: apply() draws nothing at neutral"
        );
    }
    Ok(())
}

#[test]
fn invert_flips_each_colour_channel_and_keeps_alpha() -> Result<()> {
    for api in BOTH {
        let Some(px) = one_pixel(api, [255, 0, 64, 200], &with(|v| v.invert = true))? else {
            continue;
        };
        assert!(near(px, [0, 255, 191, 200]), "{api:?}: got {px:?}");
    }
    Ok(())
}

#[test]
fn master_scales_to_black_and_halves() -> Result<()> {
    for api in BOTH {
        let white = [255, 255, 255, 255];
        let Some(black) = one_pixel(api, white, &with(|v| v.master = 0.0))? else {
            continue;
        };
        assert!(near(black, [0, 0, 0, 255]), "{api:?}: master 0: {black:?}");
        // Master wins over invert: a blacked-out inverted frame is black.
        let inverted = one_pixel(api, [0; 4], &with(|v| (v.master, v.invert) = (0.0, true)))?;
        assert!(
            inverted.is_some_and(|px| near(px, [0, 0, 0, 0])),
            "{api:?}: master 0 with invert: {inverted:?}"
        );
        let half = one_pixel(api, white, &with(|v| v.master = 0.5))?;
        assert!(
            half.is_some_and(|px| near(px, [128, 128, 128, 255])),
            "{api:?}: master 0.5: {half:?}"
        );
    }
    Ok(())
}

/// The blackout fade (U-18) draws the scene with a master of `1 - level`:
/// each mid-fade frame is darker than the one before and lighter than black,
/// and the two ends are the scene and black exactly.
#[test]
fn a_mid_fade_frame_lies_between_the_scene_and_black() -> Result<()> {
    for api in BOTH {
        let scene = [200, 120, 60, 255];
        let mut last = [255_u8; 3];
        for (step, level) in [0.0_f32, 0.25, 0.5, 0.75, 1.0].into_iter().enumerate() {
            let values = with(|v| v.master = 1.0 - level);
            let Some(frame) = one_pixel(api, scene, &values)? else {
                break;
            };
            if step == 0 {
                assert!(
                    near(frame, scene),
                    "{api:?}: level 0 is the scene: {frame:?}"
                );
            }
            if (level - 1.0).abs() < f32::EPSILON {
                assert!(
                    near(frame, [0, 0, 0, 255]),
                    "{api:?}: level 1 is black: {frame:?}"
                );
            }
            for (channel, (&now, &before)) in frame.iter().zip(&last).take(3).enumerate() {
                assert!(
                    now <= before && now <= scene[channel],
                    "{api:?}: level {level}: channel {channel} is {now}, after {before} (scene {})",
                    scene[channel]
                );
            }
            if level > 0.0 && level < 1.0 {
                assert!(
                    frame.iter().take(3).any(|&c| c > 0),
                    "{api:?}: level {level} is not yet black: {frame:?}"
                );
            }
            last = [frame[0], frame[1], frame[2]];
        }
    }
    Ok(())
}

#[test]
fn hue_turns_in_hsv_and_saturation_scales_s() -> Result<()> {
    for api in BOTH {
        let red = [255, 0, 0, 255];
        let Some(green) = one_pixel(api, red, &with(|v| v.hue = 1.0 / 3.0))? else {
            continue;
        };
        assert!(
            near(green, [0, 255, 0, 255]),
            "{api:?}: a third turn: {green:?}"
        );
        let blue = one_pixel(api, red, &with(|v| v.hue = -1.0 / 3.0))?;
        assert!(
            blue.is_some_and(|px| near(px, [0, 0, 255, 255])),
            "{api:?}: a third turn back: {blue:?}"
        );
        // HSV saturation 0 keeps V, the largest channel (Synesthesia's
        // method, R16), where a luma mix would give 0.2126 of it.
        let grey = one_pixel(api, [200, 100, 50, 255], &with(|v| v.saturation = 0.0))?;
        assert!(
            grey.is_some_and(|px| near(px, [200, 200, 200, 255])),
            "{api:?}: saturation 0 is V grey: {grey:?}"
        );
        // S = 0.75 halved is 0.375: V 200, min 125.
        let half = one_pixel(api, [200, 100, 50, 255], &with(|v| v.saturation = 0.5))?;
        assert!(
            half.is_some_and(|px| near(px, [200, 150, 125, 255])),
            "{api:?}: saturation halved: {half:?}"
        );
    }
    Ok(())
}

#[test]
fn brightness_contrast_and_gamma_move_the_tones() -> Result<()> {
    for api in BOTH {
        let mid = [128, 128, 128, 255];
        let Some(dark) = one_pixel(api, mid, &with(|v| v.brightness = 0.0))? else {
            continue;
        };
        assert!(
            near(dark, [0, 0, 0, 255]),
            "{api:?}: brightness multiplies, so 0 is black: {dark:?}"
        );
        let doubled = one_pixel(api, [100, 50, 20, 255], &with(|v| v.brightness = 2.0))?;
        assert!(
            doubled.is_some_and(|px| near(px, [200, 100, 40, 255])),
            "{api:?}: brightness 2 doubles: {doubled:?}"
        );
        let flat = one_pixel(api, [250, 10, 90, 255], &with(|v| v.contrast = 0.0))?;
        assert!(
            flat.is_some_and(|px| near(px, [128, 128, 128, 255])),
            "{api:?}: contrast 0 is mid grey: {flat:?}"
        );
        // gamma 2 raises 0.5 to 1/2: 0.7071 -> 180.
        let lifted = one_pixel(api, mid, &with(|v| v.gamma = 2.0))?;
        assert!(
            lifted.is_some_and(|px| px[0].abs_diff(181) <= 2),
            "{api:?}: gamma 2 lifts the mid-tones: {lifted:?}"
        );
    }
    Ok(())
}

#[test]
fn brightness_comes_after_gamma_as_in_synesthesia() -> Result<()> {
    for api in BOTH {
        // 0.502^(1/2) * 0.5 = 0.354 -> 90. Brightness first would give
        // (0.251)^(1/2) = 0.501 -> 128.
        let values = with(|v| (v.gamma, v.brightness) = (2.0, 0.5));
        let Some(px) = one_pixel(api, [128, 128, 128, 255], &values)? else {
            continue;
        };
        assert!(
            px[0].abs_diff(90) <= 2,
            "{api:?}: gamma, then brightness: {px:?}"
        );
        // Invert comes before contrast: 0 inverts to 1, and contrast 0.5
        // takes 1 to 0.75 -> 191. The other way round gives 64.
        let values = with(|v| (v.invert, v.contrast) = (true, 0.5));
        let after = one_pixel(api, [0, 0, 0, 255], &values)?;
        assert!(
            after.is_some_and(|px| px[0].abs_diff(191) <= 2),
            "{api:?}: invert, then contrast: {after:?}"
        );
    }
    Ok(())
}

#[test]
fn mirrors_reflect_one_half_onto_the_other_exactly() -> Result<()> {
    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        // Odd and even widths and heights: the centre column of an odd
        // size is its own mirror.
        for size in [[8, 6], [7, 5]] {
            let mut post = Post::new(gl, &caps, size)?;
            // Left half red, right half blue; bottom half red, top blue.
            let sideways = source(
                gl,
                size,
                |x, _| if x * 2 < size[0] + 1 { RED } else { BLUE },
            )?;
            post.render(&sideways, &with(|v| v.vert_mirror = true))?;
            let out = post.read_output();
            for y in 0..size[1] {
                for x in 0..size[0] {
                    // The centre column of an odd width keeps its own colour.
                    let expect = RED;
                    assert_eq!(
                        pixel(&out, size[0], x, y)?,
                        expect,
                        "{api:?} {size:?}: vert mirror, ({x},{y})"
                    );
                }
            }
            // Without the mirror the right half stays blue.
            post.render(&sideways, &MetaValues::default())?;
            assert_eq!(
                pixel(&post.read_output(), size[0], size[0] - 1, 0)?,
                BLUE,
                "{api:?} {size:?}: unmirrored"
            );

            let upright = source(
                gl,
                size,
                |_, y| if y * 2 < size[1] - 1 { BLUE } else { RED },
            )?;
            post.render(&upright, &with(|v| v.hor_mirror = true))?;
            let out = post.read_output();
            for y in 0..size[1] {
                // The centre row of an odd height is its own mirror.
                let centre = size[1] % 2 == 1 && y == size[1] / 2;
                let expect = if centre { RED } else { BLUE };
                assert_eq!(
                    pixel(&out, size[0], 0, y)?,
                    expect,
                    "{api:?} {size:?}: hor mirror shows the top on the bottom, row {y}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn a_mirror_is_a_true_reflection_of_a_gradient() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let size = [9, 4];
        let mut post = Post::new(gl, &caps, size)?;
        let src = source(gl, size, |x, _| [(x * 20) as u8, 0, 0, 255])?;
        post.render(&src, &with(|v| v.vert_mirror = true))?;
        let out = post.read_output();
        for x in 0..size[0] {
            let from = if x * 2 > size[0] - 1 {
                size[0] - 1 - x
            } else {
                x
            };
            assert_eq!(
                pixel(&out, size[0], x, 1)?[0],
                (from * 20) as u8,
                "{api:?}: column {x} shows column {from}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_size_change_reallocates_the_target_and_apply_runs_only_when_needed() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut post = Post::new(gl, &caps, [4, 4])?;
        let src = source(gl, [6, 2], |_, _| [10, 20, 30, 255])?;
        let before = gl.shader_compiles();
        assert!(
            post.apply(&src, &with(|v| v.invert = true))?,
            "{api:?}: a changed picture renders"
        );
        assert_eq!(
            post.size(),
            [6, 2],
            "{api:?}: the target followed the source"
        );
        assert_eq!(
            gl.shader_compiles(),
            before,
            "{api:?}: no shader compiles after the stage is built"
        );
        let px = pixel(&post.read_output(), 6, 5, 1)?;
        assert!(near(px, [245, 235, 225, 255]), "{api:?}: {px:?}");
    }
    Ok(())
}

#[test]
fn limit_colors_ramps_black_low_high_white_over_root_luminance() -> Result<()> {
    let values = with(|v| {
        v.limit_colors = true;
        v.low_color = [0.0, 0.0, 1.0];
        v.high_color = [1.0, 1.0, 0.0];
    });
    for api in BOTH {
        // sqrt(luminance) of 0, 1/3, 2/3 and 1 lands on each stop: grey 28
        // is 0.110 (root 0.331), grey 113 is 0.443 (root 0.666).
        for (input, expected, what) in [
            ([0, 0, 0, 255], [0, 0, 0, 255], "black stays black"),
            ([28, 28, 28, 255], [0, 0, 253, 255], "a ninth is Low Color"),
            (
                [113, 113, 113, 77],
                [255, 255, 0, 77],
                "four ninths is High Color, alpha kept",
            ),
            (
                [255, 255, 255, 255],
                [255, 255, 255, 255],
                "white stays white",
            ),
        ] {
            let Some(px) = one_pixel(api, input, &values)? else {
                continue;
            };
            assert!(
                px.iter().zip(&expected).all(|(a, e)| a.abs_diff(*e) <= 4),
                "{api:?}: {what}: {px:?}"
            );
        }
    }
    Ok(())
}

/// Values that put the picture into `colours`, by `amount`.
fn palette(colours: &[[u8; 3]], amount: f32) -> MetaValues {
    let mut values = MetaValues::default().with_palette(Ramp::new(colours));
    values.palette_amount = amount;
    values
}

#[test]
fn a_palette_ramps_from_black_through_its_colours_over_root_luminance() -> Result<()> {
    const BLUE: [u8; 3] = [0, 0, 255];
    const RED: [u8; 3] = [255, 0, 0];
    const YELLOW: [u8; 3] = [255, 255, 0];
    // sqrt(luminance): grey 28 is a third of the way, 113 two thirds.
    let grey = |v: u8, a: u8| [v, v, v, a];
    for api in BOTH {
        for (colours, input, expected, what) in [
            // Written light to dark: the ramp sorts them.
            (
                &[YELLOW, RED, BLUE][..],
                grey(0, 255),
                [0, 0, 0, 255],
                "black stays black",
            ),
            (
                &[YELLOW, RED, BLUE][..],
                grey(28, 255),
                [0, 0, 253, 255],
                "a third of the way is the darkest",
            ),
            (
                &[YELLOW, RED, BLUE][..],
                grey(113, 77),
                [255, 0, 0, 77],
                "two thirds is the middle one, alpha kept",
            ),
            (
                &[YELLOW, RED, BLUE][..],
                grey(255, 255),
                [255, 255, 0, 255],
                "white is the lightest, not white",
            ),
            (
                &[RED][..],
                grey(255, 255),
                [255, 0, 0, 255],
                "one colour is a tint",
            ),
            (
                &[BLUE, RED, YELLOW, [255, 255, 128], [255; 3]][..],
                grey(255, 255),
                [255; 4],
                "five colours reach the fifth",
            ),
        ] {
            let Some(px) = one_pixel(api, input, &palette(colours, 1.0))? else {
                continue;
            };
            assert!(
                px.iter().zip(&expected).all(|(a, e)| a.abs_diff(*e) <= 4),
                "{api:?}: {what}: {px:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_palettes_amount_mixes_it_over_the_picture_and_zero_is_skipped() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut post = Post::new(gl, &caps, [1, 1])?;
        let src = source(gl, [1, 1], |_, _| [255; 4])?;
        assert!(
            !post.apply(&src, &palette(&[[255, 0, 0]], 0.0))?,
            "{api:?}: at 0 nothing is drawn"
        );
        assert!(
            post.apply(&src, &palette(&[[255, 0, 0]], 0.5))?,
            "{api:?}: half is a pass"
        );
        let half = pixel(&post.read_output(), 1, 0, 0)?;
        assert!(near(half, [255, 128, 128, 255]), "{api:?}: half: {half:?}");
        // A pass with no palette after one with it: the old uniforms do not
        // linger.
        post.render(&src, &MetaValues::default())?;
        let after = pixel(&post.read_output(), 1, 0, 0)?;
        assert_eq!(after, [255; 4], "{api:?}: no palette is the input again");
    }
    Ok(())
}

#[test]
fn a_palette_comes_after_limit_colors_and_before_invert() -> Result<()> {
    for api in BOTH {
        let both = with(|v| {
            v.limit_colors = true;
            v.high_color = [0.0, 0.0, 0.0];
            v.invert = true;
            v.palette = Ramp::new(&[[255, 0, 0]]);
        });
        // Grey 113 is Limit Colors' High Color, here black; the palette
        // keeps black, and invert makes it white.
        let Some(px) = one_pixel(api, [113, 113, 113, 255], &both)? else {
            continue;
        };
        assert!(
            px[1] >= 240 && px[2] >= 240,
            "{api:?}: limit, palette, invert: {px:?}"
        );
    }
    Ok(())
}

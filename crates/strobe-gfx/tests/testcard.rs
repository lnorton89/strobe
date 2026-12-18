// ============================================================================
// Module:       testcard (integration test)
// Description:  The output test card at known pixels in both dialects: the
//               corner marks, the grey ramp, the frames and the moving bar,
//               with the picture it stands in for untouched.
//
// Dependencies: anyhow; strobe-gfx (headless context, test card, gl)
// ============================================================================

//! Test-card tests.
//!
//! Every shape is placed in whole pixels, so each probe below is arithmetic.
//! Like `post.rs`, each test opens a headless EGL context and reports a skip
//! when none exists, unless `STROBE_REQUIRE_HEADLESS_GL` is set.

use anyhow::{Result, anyhow};
use strobe_gfx::gl::{Format, Sampling};
use strobe_gfx::{Api, Caps, Headless, TestCard};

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

fn pixel(pixels: &[u8], width: i32, x: i32, y: i32) -> Result<[u8; 3]> {
    let offset = ((y * width + x) * 4) as usize;
    let px = pixels
        .get(offset..offset + 3)
        .ok_or_else(|| anyhow!("readback too short at ({x}, {y})"))?;
    Ok([px[0], px[1], px[2]])
}

fn near(actual: [u8; 3], expected: [u8; 3]) -> bool {
    actual
        .iter()
        .zip(&expected)
        .all(|(a, e)| a.abs_diff(*e) <= 2)
}

#[test]
fn the_corners_the_ramp_and_the_frames_are_where_they_are_drawn() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let size = [640, 360];
        let mut card = TestCard::new(gl, &caps, size)?;
        card.render(size, 0.0)?;
        let out = card.read_output();
        for ((x, y), want, what) in [
            ((1, 1), [255, 0, 0], "top left red"),
            ((638, 1), [0, 255, 0], "top right green"),
            ((1, 358), [0, 0, 255], "bottom left blue"),
            ((638, 358), [255, 255, 255], "bottom right white"),
        ] {
            assert!(
                near(pixel(&out, size[0], x, y)?, want),
                "{api:?}: the {what} corner mark"
            );
        }
        // Sixteen ramp steps across x 64..576 (32 px each), y 288..324.
        for step in 0..16 {
            let x = 64 + step * 32 + 16;
            let want = (step as f32 * 255.0 / 15.0).round() as u8;
            let got = pixel(&out, size[0], x, 306)?;
            assert!(
                near(got, [want; 3]),
                "{api:?}: ramp step {step} is grey {want}, got {got:?}"
            );
        }
        // 16:9 fills 640x360, so its frame is the picture's edge: yellow
        // on the left edge, mid-height. The 4:3 frame is 480 wide, centred
        // at x 80: cyan there.
        assert!(
            near(pixel(&out, size[0], 0, 180)?, [255, 230, 51]),
            "{api:?}: the 16:9 frame on the left edge"
        );
        assert!(
            near(pixel(&out, size[0], 80, 180)?, [26, 230, 230]),
            "{api:?}: the 4:3 frame's left side"
        );
        // Inside both frames, off the grid: the dark background.
        assert!(
            near(pixel(&out, size[0], 100, 100)?, [26, 26, 26]),
            "{api:?}: the background between grid lines"
        );
    }
    Ok(())
}

#[test]
fn the_bar_moves_and_the_picture_it_replaces_is_untouched() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let size = [640, 360];
        let picture = gl
            .texture_2d(
                1,
                1,
                Format::Rgba8,
                Sampling::LINEAR_CLAMP,
                Some(&[10, 20, 30, 255]),
            )
            .map_err(|e| anyhow!(e))?;
        let mut card = TestCard::new(gl, &caps, size)?;
        card.render(size, 0.0)?;
        let first = card.read_output();
        card.render(size, 2.0)?;
        let second = card.read_output();
        // The bar's band is 90 to 95 per cent of the height: y 324..342.
        let at = |frame: &[u8], x| pixel(frame, size[0], x, 330);
        assert!(
            near(at(&first, 1)?, [255, 255, 255]),
            "{api:?}: bar at the left at 0 s"
        );
        assert!(
            near(at(&first, 320)?, [51, 51, 51]),
            "{api:?}: not at the middle at 0 s"
        );
        assert!(
            near(at(&second, 321)?, [255, 255, 255]),
            "{api:?}: bar at the middle at 2 s"
        );
        let fbo = gl.framebuffer(&picture).map_err(|e| anyhow!(e))?;
        assert_eq!(
            gl.read_rgba8(&fbo, 1, 1),
            [10, 20, 30, 255],
            "{api:?}: the card leaves the picture it stands in for alone"
        );
    }
    Ok(())
}

// ============================================================================
// Module:       vr (integration test)
// Description:  Draws an eye's view of a picture on VR's curved screen on
//               headless GL, in both dialects, and checks which texel each
//               part of the view sees.
//
// Dependencies: anyhow; strobe-gfx (headless context, vr)
// ============================================================================

//! The VR eye program against a real GLSL compiler (D577).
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

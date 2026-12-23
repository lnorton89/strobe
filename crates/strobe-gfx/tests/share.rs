// ============================================================================
// Module:       share (integration test)
// Description:  The share stage against a real GLSL compiler: UYVY packing
//               (BT.709, limited range, rows top first), scaling, an odd
//               width, blackout, the texture a Spout sender is handed, and
//               a steady state that asks the driver nothing.
//
// Dependencies: anyhow; strobe-gfx (headless context, share stage, gl)
// ============================================================================

//! Share stage tests.
//!
//! The stage's CPU twin, `strobe_output::pixel::to_uyvy`, is tested against
//! the BT.709 equations; this checks the shader gives the same bytes for the
//! same colours, in both dialects. Like `render.rs`, each test opens a
//! headless EGL context (Mesa llvmpipe on CI) and reports a skip when none
//! exists, unless `STROBE_REQUIRE_HEADLESS_GL` is set.

use anyhow::{Result, anyhow};
use strobe_gfx::gl::{Format, Gl, Sampling, Texture};
use strobe_gfx::share::{ShareStage, Want};
use strobe_gfx::{Api, Caps, Headless};

const BOTH: [Api; 2] = [Api::DesktopCore33, Api::Gles30];

/// Frames to wait for a fenced read to arrive before giving up. The ring is
/// three deep, so three is the least; a driver may take a few more.
const PATIENCE: usize = 30;

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

/// BT.709 limited range for the primaries: `(Cb, Y, Cr)`, the values
/// `strobe_output::pixel`'s tests derive from the equations.
const RED_UYVY: [u8; 3] = [102, 63, 240];
const GREEN_UYVY: [u8; 3] = [42, 173, 26];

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

/// A `width` x `height` texture whose rows hold `rows` in GL's order,
/// bottom row first, each row one colour.
fn source(gl: &Gl, width: i32, height: i32, rows: &[[u8; 4]]) -> Result<Texture> {
    let mut data = Vec::new();
    for row in rows.iter().take(height as usize) {
        for _ in 0..width {
            data.extend_from_slice(row);
        }
    }
    gl.texture_2d(
        width,
        height,
        Format::Rgba8,
        Sampling::LINEAR_CLAMP,
        Some(&data),
    )
    .map_err(|e| anyhow!("source texture: {e}"))
}

fn pixels_only(size: Option<[i32; 2]>, black: bool) -> Want {
    Want {
        size,
        black,
        texture: false,
        pixels: true,
        tag: 0,
        stamp: 0,
    }
}

/// Prepares frames until a UYVY picture arrives, and returns it with its
/// size.
fn arrival(
    gl: &Gl,
    stage: &mut ShareStage,
    picture: &Texture,
    want: Want,
) -> Result<(Vec<u8>, [u32; 2])> {
    for _ in 0..PATIENCE {
        stage
            .prepare(picture, want)
            .map_err(|e| anyhow!("prepare: {e}"))?;
        gl.finish();
        if let Some((bytes, size)) = stage.take_pixels() {
            return Ok((bytes.to_vec(), size));
        }
    }
    Err(anyhow!("no picture arrived in {PATIENCE} frames"))
}

fn near(actual: u8, expected: u8) -> bool {
    actual.abs_diff(expected) <= 2
}

/// One UYVY pair: `[Cb, Y0, Cr, Y1]` for a flat colour.
fn pair([cb, y, cr]: [u8; 3]) -> [u8; 4] {
    [cb, y, cr, y]
}

fn assert_pair(actual: &[u8], expected: [u8; 4], what: &str) {
    assert!(
        actual.len() == 4 && actual.iter().zip(expected).all(|(a, e)| near(*a, e)),
        "{what}: expected {expected:?}, got {actual:?}"
    );
}

#[test]
fn pixels_arrive_as_uyvy_with_the_top_row_first() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut stage = ShareStage::new(gl, &caps).map_err(|e| anyhow!("{e}"))?;
        // GL's first row is the bottom: green below, red above.
        let picture = source(gl, 2, 2, &[GREEN, RED])?;
        let (bytes, size) = arrival(gl, &mut stage, &picture, pixels_only(None, false))?;
        assert_eq!(size, [2, 2], "{api:?}: the picture's own size");
        assert_eq!(bytes.len(), 8, "{api:?}: a UYVY pair a row, two rows");
        assert_pair(&bytes[..4], pair(RED_UYVY), &format!("{api:?} top row"));
        assert_pair(
            &bytes[4..],
            pair(GREEN_UYVY),
            &format!("{api:?} bottom row"),
        );
    }
    Ok(())
}

#[test]
fn a_chosen_size_scales_the_picture_and_an_odd_width_drops_a_column() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut stage = ShareStage::new(gl, &caps).map_err(|e| anyhow!("{e}"))?;
        let picture = source(gl, 2, 2, &[RED, RED])?;

        let (bytes, size) = arrival(gl, &mut stage, &picture, pixels_only(Some([8, 4]), false))?;
        assert_eq!(size, [8, 4], "{api:?}: the size asked for");
        assert_eq!(bytes.len(), 8 * 4 * 2, "{api:?}: two bytes a pixel");
        for (index, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
            assert_pair(chunk, pair(RED_UYVY), &format!("{api:?} pair {index}"));
        }

        let (bytes, size) = arrival(gl, &mut stage, &picture, pixels_only(Some([7, 4]), false))?;
        assert_eq!(size, [6, 4], "{api:?}: UYVY pairs need an even width");
        assert_eq!(bytes.len(), 6 * 4 * 2, "{api:?}: and the bytes agree");
    }
    Ok(())
}

#[test]
fn a_blackout_packs_black_whatever_the_picture() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut stage = ShareStage::new(gl, &caps).map_err(|e| anyhow!("{e}"))?;
        let picture = source(gl, 2, 2, &[RED, RED])?;
        let (bytes, _) = arrival(gl, &mut stage, &picture, pixels_only(None, true))?;
        for (index, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
            assert_pair(chunk, [128, 16, 128, 16], &format!("{api:?} pair {index}"));
        }
    }
    Ok(())
}

#[test]
fn a_texture_is_the_pictures_own_unless_it_must_change() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut stage = ShareStage::new(gl, &caps).map_err(|e| anyhow!("{e}"))?;
        let picture = source(gl, 4, 2, &[BLACK, BLACK])?;
        let own = picture.share();
        let texture = |size, black| Want {
            size,
            black,
            texture: true,
            pixels: false,
            tag: 0,
            stamp: 0,
        };

        let shared = stage
            .prepare(&picture, texture(None, false))
            .map_err(|e| anyhow!("{e}"))?;
        assert_eq!(shared, Some(own), "{api:?}: nothing drawn at its own size");
        let same = stage
            .prepare(&picture, texture(Some([4, 2]), false))
            .map_err(|e| anyhow!("{e}"))?;
        assert_eq!(
            same,
            Some(own),
            "{api:?}: a sender asking for that size too"
        );

        let scaled = stage
            .prepare(&picture, texture(Some([8, 4]), false))
            .map_err(|e| anyhow!("{e}"))?
            .ok_or_else(|| anyhow!("{api:?}: a scaled texture was asked for"))?;
        assert_ne!(scaled.id, own.id, "{api:?}: the stage's own target");
        assert_eq!(
            (scaled.width, scaled.height),
            (8, 4),
            "{api:?}: at the size asked for"
        );

        let blacked = stage
            .prepare(&picture, texture(None, true))
            .map_err(|e| anyhow!("{e}"))?
            .ok_or_else(|| anyhow!("{api:?}: a blackout texture was asked for"))?;
        assert_ne!(blacked.id, own.id, "{api:?}: black is not the picture");
        assert_eq!(
            (blacked.width, blacked.height),
            (4, 2),
            "{api:?}: at the picture's size"
        );

        let nothing = stage
            .prepare(
                &picture,
                Want {
                    size: None,
                    black: false,
                    texture: false,
                    pixels: false,
                    tag: 0,
                    stamp: 0,
                },
            )
            .map_err(|e| anyhow!("{e}"))?;
        assert_eq!(nothing, None, "{api:?}: no sender, no work");
    }
    Ok(())
}

#[test]
fn a_picture_is_taken_once_and_steady_state_asks_the_driver_nothing() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut stage = ShareStage::new(gl, &caps).map_err(|e| anyhow!("{e}"))?;
        let picture = source(gl, 2, 2, &[RED, RED])?;
        let want = pixels_only(None, false);
        arrival(gl, &mut stage, &picture, want)?;
        assert!(stage.take_pixels().is_none(), "{api:?}: taken once");

        let queries = gl.state_queries();
        let objects = gl.live_objects();
        for _ in 0..10 {
            stage.prepare(&picture, want).map_err(|e| anyhow!("{e}"))?;
        }
        assert_eq!(
            gl.state_queries(),
            queries,
            "{api:?}: preparing a frame must not query the driver (D497)"
        );
        assert_eq!(
            gl.live_objects(),
            objects,
            "{api:?}: and must not allocate once the size is known"
        );
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

/// The blackout fade (U-18) hands the senders the picture dimmed by the post
/// stage; the sent luma falls from the scene's toward black's as the master
/// falls, and the ends are the scene and black.
#[test]
fn a_shared_frame_mid_fade_lies_between_the_scene_and_black() -> Result<()> {
    use strobe_gfx::Post;
    use strobe_scene::meta::MetaValues;
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut stage = ShareStage::new(gl, &caps).map_err(|e| anyhow!("{e}"))?;
        let mut post = Post::new(gl, &caps, [2, 2]).map_err(|e| anyhow!("{e}"))?;
        let scene = source(gl, 2, 2, &[RED, RED])?;
        let mut lumas = Vec::new();
        for master in [1.0_f32, 0.5, 0.25, 0.0] {
            let values = MetaValues {
                master,
                ..MetaValues::default()
            };
            post.render(&scene, &values).map_err(|e| anyhow!("{e}"))?;
            // The readback is pipelined: a picture arrives a frame or two
            // after it was handed over, so hand this level over until the
            // older ones have drained and read the last that arrives.
            let mut bytes = Vec::new();
            for _ in 0..4 {
                bytes = arrival(
                    gl,
                    &mut stage,
                    post.output_texture(),
                    pixels_only(None, false),
                )?
                .0;
            }
            lumas.push(bytes.get(1).copied().ok_or_else(|| anyhow!("no luma"))?);
        }
        assert!(
            near(lumas[0], RED_UYVY[1]),
            "{api:?}: level 0 is the scene: {lumas:?}"
        );
        assert!(near(lumas[3], 16), "{api:?}: level 1 is black: {lumas:?}");
        assert!(
            lumas.windows(2).all(|w| w[0] > w[1]),
            "{api:?}: each frame is darker than the last: {lumas:?}"
        );
    }
    Ok(())
}

#[test]
fn one_read_serves_every_sender_and_comes_back_with_the_tag_it_began_with() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut stage = ShareStage::new(gl, &caps).map_err(|e| anyhow!("{e}"))?;
        let picture = source(gl, 2, 2, &[GREEN, RED])?;
        let mut frames = 0_u64;
        let mut seen = None;
        for frame in 0..PATIENCE {
            // The tag names the senders due this frame (D1076); the first
            // frame's is 0b101, the rest 0b010.
            let tag = if frame == 0 { 0b101 } else { 0b010 };
            stage
                .prepare(
                    &picture,
                    Want {
                        tag,
                        stamp: 1000 + u64::try_from(frame)?,
                        ..pixels_only(None, false)
                    },
                )
                .map_err(|e| anyhow!("prepare: {e}"))?;
            frames += 1;
            gl.finish();
            if let Some((_, _, tag)) = stage.take_tagged() {
                seen = Some(tag);
                break;
            }
        }
        assert_eq!(
            seen,
            Some(0b101),
            "{api:?}: the first read arrives with the first frame's tag"
        );
        assert_eq!(
            stage.frame_stamp(),
            1000,
            "{api:?}: and with the instant the first frame was drawn (D1101)"
        );
        assert_eq!(
            stage.captures(),
            frames,
            "{api:?}: one pack and read a frame that asked, however many senders take it"
        );
        let before = stage.captures();
        stage
            .prepare(
                &picture,
                Want {
                    pixels: false,
                    texture: true,
                    ..pixels_only(None, false)
                },
            )
            .map_err(|e| anyhow!("prepare: {e}"))?;
        assert_eq!(
            stage.captures(),
            before,
            "{api:?}: a frame that wants only the texture reads nothing back"
        );
    }
    Ok(())
}

/// A host that stops asking for pixels and asks again (the last NDI receiver
/// left and another came) forgets the reads still in the ring: the first
/// picture after that was drawn after it, not before the pause.
#[test]
fn reads_forgotten_after_a_pause_bring_no_picture_from_before_it() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut stage = ShareStage::new(gl, &caps).map_err(|e| anyhow!("{e}"))?;
        let red = source(gl, 2, 2, &[RED, RED])?;
        let green = source(gl, 2, 2, &[GREEN, GREEN])?;
        let want = pixels_only(None, false);
        arrival(gl, &mut stage, &red, want)?;
        // Two more reads of red under way and one arrived, none taken.
        for _ in 0..2 {
            stage.prepare(&red, want).map_err(|e| anyhow!("{e}"))?;
            gl.finish();
        }
        // The pause: frames that ask for no pixels.
        let texture_only = Want {
            pixels: false,
            texture: true,
            ..want
        };
        stage
            .prepare(&red, texture_only)
            .map_err(|e| anyhow!("{e}"))?;
        stage.forget_reads();
        let (bytes, _) = arrival(gl, &mut stage, &green, want)?;
        for (index, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
            assert_pair(chunk, pair(GREEN_UYVY), &format!("{api:?} pair {index}"));
        }
    }
    Ok(())
}

/// The picture's size changes while a sender reads it (a new output size, a
/// render scale): no picture of the old size, and none of the old bytes at
/// the new size, is handed over after the change.
#[test]
fn a_size_that_changes_mid_stream_hands_over_only_whole_pictures_of_the_new_size() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut stage = ShareStage::new(gl, &caps).map_err(|e| anyhow!("{e}"))?;
        let red = source(gl, 2, 2, &[RED, RED])?;
        let green = source(gl, 2, 2, &[GREEN, GREEN])?;
        arrival(gl, &mut stage, &red, pixels_only(Some([8, 4]), false))?;
        // Reads of the old size are under way when the size changes.
        stage
            .prepare(&red, pixels_only(Some([8, 4]), false))
            .map_err(|e| anyhow!("{e}"))?;
        let mut taken = 0;
        for _ in 0..PATIENCE {
            stage
                .prepare(&green, pixels_only(Some([4, 2]), false))
                .map_err(|e| anyhow!("{e}"))?;
            gl.finish();
            if let Some((bytes, size)) = stage.take_pixels() {
                taken += 1;
                assert_eq!(size, [4, 2], "{api:?}: only the new size");
                assert_eq!(bytes.len(), 4 * 2 * 2, "{api:?}: and its bytes");
                for (index, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
                    assert_pair(chunk, pair(GREEN_UYVY), &format!("{api:?} pair {index}"));
                }
            }
        }
        assert!(taken > 0, "{api:?}: pictures flow again at the new size");
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

/// Sizes no multiple of anything: an odd width and height at the picture's
/// own size, and one pixel. Rows stay top first and whole, with no padding.
#[test]
fn odd_sizes_and_one_pixel_pack_whole_rows_top_first() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let mut stage = ShareStage::new(gl, &caps).map_err(|e| anyhow!("{e}"))?;
        // GL's first row is the bottom: green everywhere but the top row.
        let mut rows = vec![GREEN; 766];
        rows.push(RED);
        let picture = source(gl, 1365, 767, &rows)?;
        let (bytes, size) = arrival(gl, &mut stage, &picture, pixels_only(None, false))?;
        assert_eq!(size, [1364, 767], "{api:?}: the even width below");
        assert_eq!(bytes.len(), 1364 * 2 * 767, "{api:?}: two bytes a pixel");
        let row = 1364 * 2;
        let (top, rest) = bytes.split_at(row);
        for (index, chunk) in top.as_chunks::<4>().0.iter().enumerate() {
            assert_pair(chunk, pair(RED_UYVY), &format!("{api:?} top pair {index}"));
        }
        for (index, chunk) in rest.as_chunks::<4>().0.iter().enumerate() {
            assert_pair(
                chunk,
                pair(GREEN_UYVY),
                &format!("{api:?} lower pair {index}"),
            );
        }

        let dot = source(gl, 1, 1, &[RED])?;
        let (bytes, size) = arrival(gl, &mut stage, &dot, pixels_only(None, false))?;
        assert_eq!(size, [2, 1], "{api:?}: one pixel is sent as a pair");
        assert_pair(&bytes, pair(RED_UYVY), &format!("{api:?} the one pair"));
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

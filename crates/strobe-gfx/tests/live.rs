// ============================================================================
// Module:       live (integration test)
// Description:  A live source (camera, Spout, NDI) behind syn_Media against a
//               real GLSL compiler: its
//               pictures show upright with syn_MediaType 3 in one reused
//               texture, a failure reads black and is said once, and the
//               frames ask the driver nothing.
//
// Dependencies: anyhow; strobe-gfx (headless context, player, live),
//               strobe-scene
// ============================================================================

//! Live-source tests (backlog M-04, D528; Spout and NDI input, D575).
//!
//! A fake [`LiveSources`] hands out one mailbox per source, and the
//! test plays the capture thread by putting pictures in it. Its own test
//! binary, because the sources are installed process-wide. Like
//! `render.rs` these report a skip when no headless context exists, unless
//! `STROBE_REQUIRE_HEADLESS_GL` is set.

use anyhow::{Result, anyhow};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use strobe_gfx::live::{Kind, LiveFrame, LiveSources, Mailbox, Source};
use strobe_gfx::{Api, Caps, FrameInputs, Headless, MediaRequest, Mouse, Options, ScenePlayer};
use strobe_scene::SceneFolder;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::ControlBank;
use strobe_scene::scene::SceneDef;

const BOTH: [Api; 2] = [Api::DesktopCore33, Api::Gles30];
const SIZE: i32 = 4;

/// Reads `syn_Media` and puts `syn_MediaType / 4` in blue (3 reads 191).
const SHADER: &str = r#"
vec4 renderMain() {
    vec4 m = texture(syn_Media, _uv);
    return vec4(m.rg, syn_MediaType / 4.0, 1.0);
}"#;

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

/// One mailbox per source, as the app's registry would keep, and every
/// source asked for, by kind.
#[derive(Default)]
struct Fake(Mutex<HashMap<(Kind, String), Mailbox>>);

impl LiveSources for Fake {
    fn open(&self, source: Source<'_>) -> Mailbox {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry((source.kind, source.name.to_string()))
            .or_default()
            .clone()
    }
}

/// This process's sources, installed the first time they are asked for.
fn sources() -> &'static Fake {
    static SOURCES: std::sync::OnceLock<Arc<Fake>> = std::sync::OnceLock::new();
    SOURCES.get_or_init(|| {
        let fake = Arc::new(Fake::default());
        strobe_gfx::live::install(fake.clone());
        fake
    })
}

/// The capture side of the source of `kind` called `name`.
fn capture(kind: Kind, name: &str) -> Mailbox {
    sources().open(Source { kind, name })
}

/// Drops the sources' own clone of camera `name`'s mailbox, which the app's
/// registry never holds (it keeps a weak one).
fn forget(name: &str) {
    sources()
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(Kind::Camera, name.to_string()));
}

/// The capture side of camera `name`.
fn camera(name: &str) -> Mailbox {
    capture(Kind::Camera, name)
}

fn scene() -> Result<SceneFolder> {
    Ok(SceneFolder {
        dir: PathBuf::from("."),
        def: SceneDef::parse("{}", "test")?,
        shader: SHADER.to_string(),
        pass_shaders: Vec::new(),
        script: None,
    })
}

/// A picture, bottom row first: `bottom` in the lower half, `top` above.
fn picture(bottom: [u8; 4], top: [u8; 4]) -> LiveFrame {
    let side = SIZE as usize;
    let mut rgba = Vec::with_capacity(side * side * 4);
    for row in 0..side {
        let color = if row < side / 2 { bottom } else { top };
        for _ in 0..side {
            rgba.extend_from_slice(&color);
        }
    }
    LiveFrame {
        width: SIZE as u32,
        height: SIZE as u32,
        rgba,
        captured: None,
    }
}

fn render(player: &mut ScenePlayer, scene: &SceneFolder, frame: u64) -> Result<Vec<u8>> {
    let controls = ControlBank::new(scene.def.controls.clone())?;
    let audio = vec![0.0; SCALARS.len()];
    player.render(&FrameInputs {
        time: frame as f32 / 60.0,
        frame,
        mouse: Mouse::default(),
        audio: &audio,
        controls: &controls,
        transitions: &[],
    });
    Ok(player.read_output())
}

/// The pixel at `(x, y)`, `y` counted from the top (readback order).
fn pixel(pixels: &[u8], x: i32, y: i32) -> Result<[u8; 4]> {
    let offset = ((y * SIZE + x) * 4) as usize;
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

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

#[test]
fn a_camera_shows_upright_as_type_3_in_one_texture() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = scene()?;
        let name = format!("Shows {api:?}");
        let capture = camera(&name);
        let mut player = ScenePlayer::new(gl, &caps, &scene, [SIZE, SIZE], Options::default())?;
        player.choose_media(Some(MediaRequest::for_path(
            strobe_scene::camera::path_for(&name),
        )));
        assert!(
            player.media_loading(),
            "{api:?}: waiting for a first picture"
        );
        let px = pixel(&render(&mut player, &scene, 0)?, 1, 1)?;
        assert!(near(px, [0, 0, 0, 255]), "{api:?}: black before it: {px:?}");

        capture.put(picture(RED, GREEN));
        let pixels = render(&mut player, &scene, 1)?;
        let (bottom, top) = (pixel(&pixels, 1, 3)?, pixel(&pixels, 1, 0)?);
        assert!(
            near(bottom, [255, 0, 191, 255]) && near(top, [0, 255, 191, 255]),
            "{api:?}: upright, type 3: bottom {bottom:?}, top {top:?}"
        );
        assert!(!player.media_loading(), "{api:?}: no longer loading");

        // Later pictures go into the same texture, asking the driver nothing.
        let queries = gl.state_queries();
        for frame in 2..12 {
            let (bottom, top) = if frame % 2 == 0 {
                (GREEN, RED)
            } else {
                (RED, GREEN)
            };
            capture.put(picture(bottom, top));
            render(&mut player, &scene, frame)?;
        }
        let pixels = render(&mut player, &scene, 12)?;
        assert!(
            near(pixel(&pixels, 1, 3)?, [255, 0, 191, 255]),
            "{api:?}: the newest picture shows"
        );
        assert_eq!(
            gl.state_queries(),
            queries,
            "{api:?}: camera frames queried the driver (D497)"
        );
        let stats = capture.stats();
        assert_eq!(stats.taken, 11, "{api:?}: one picture a frame: {stats:?}");
        assert!(
            capture.buffer().capacity() > 0,
            "{api:?}: buffers come back"
        );
        if let Some(code) = gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
    }
    Ok(())
}

#[test]
fn a_failing_camera_reads_black_says_so_once_and_comes_back() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = scene()?;
        let name = format!("Fails {api:?}");
        let capture = camera(&name);
        let mut player = ScenePlayer::new(gl, &caps, &scene, [SIZE, SIZE], Options::default())?;
        player.choose_media(Some(MediaRequest::for_path(
            strobe_scene::camera::path_for(&name),
        )));
        capture.put(picture(RED, RED));
        render(&mut player, &scene, 0)?;
        capture.fail("unplugged".to_string(), "plug it back in".to_string());
        let px = pixel(&render(&mut player, &scene, 1)?, 1, 1)?;
        assert!(near(px, [0, 0, 0, 255]), "{api:?}: black, type 0: {px:?}");
        let problems = player.take_asset_problems();
        assert!(
            problems.len() == 1
                && problems[0].asset == "syn_Media"
                && problems[0].message == "unplugged"
                && problems[0].action.as_deref() == Some("plug it back in")
                && problems[0].path.starts_with("camera:"),
            "{api:?}: said once, with its action: {problems:?}"
        );
        render(&mut player, &scene, 2)?;
        assert!(
            player.take_asset_problems().is_empty(),
            "{api:?}: and not again"
        );
        capture.put(picture(GREEN, GREEN));
        let px = pixel(&render(&mut player, &scene, 3)?, 1, 1)?;
        assert!(near(px, [0, 255, 191, 255]), "{api:?}: back: {px:?}");
    }
    Ok(())
}

#[test]
fn a_spout_sender_and_an_ndi_source_show_as_type_3_by_their_own_kind() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = scene()?;
        for kind in [Kind::Spout, Kind::Ndi] {
            // The same name as a camera's: the kind keeps them apart.
            let name = format!("Feed {api:?}");
            let feed = capture(kind, &name);
            let mut player = ScenePlayer::new(gl, &caps, &scene, [SIZE, SIZE], Options::default())?;
            player.choose_media(Some(MediaRequest::for_path(strobe_scene::live::path_for(
                kind, &name,
            ))));
            feed.put(picture(GREEN, RED));
            let pixels = render(&mut player, &scene, 0)?;
            let (bottom, top) = (pixel(&pixels, 1, 3)?, pixel(&pixels, 1, 0)?);
            assert!(
                near(bottom, [0, 255, 191, 255]) && near(top, [255, 0, 191, 255]),
                "{api:?} {kind}: upright, type 3: bottom {bottom:?}, top {top:?}"
            );
            assert_eq!(
                camera(&name).stats().put,
                0,
                "{api:?} {kind}: the camera of that name was not fed"
            );
            feed.fail("closed".to_string(), "start it again".to_string());
            let px = pixel(&render(&mut player, &scene, 1)?, 1, 1)?;
            assert!(
                near(px, [0, 0, 0, 255]),
                "{api:?} {kind}: lost reads black: {px:?}"
            );
            let problems = player.take_asset_problems();
            assert!(
                problems.len() == 1 && problems[0].path.starts_with(kind.prefix()),
                "{api:?} {kind}: said once: {problems:?}"
            );
        }
    }
    Ok(())
}

/// Two players show one camera (both scenes of a crossfade, the two eyes of
/// a headset): both show every picture, whichever polls first (D1145).
#[test]
fn two_players_of_one_camera_both_show_every_picture() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = scene()?;
        let name = format!("Shared {api:?}");
        let capture = camera(&name);
        let make = || -> Result<ScenePlayer> {
            let mut player = ScenePlayer::new(gl, &caps, &scene, [SIZE, SIZE], Options::default())?;
            player.choose_media(Some(MediaRequest::for_path(
                strobe_scene::camera::path_for(&name),
            )));
            Ok(player)
        };
        let (mut first, mut second) = (make()?, make()?);
        for frame in 0..6 {
            let color = if frame % 2 == 0 { RED } else { GREEN };
            capture.put(picture(color, color));
            for (which, player) in [("first", &mut first), ("second", &mut second)] {
                let px = pixel(&render(player, &scene, frame)?, 1, 1)?;
                assert!(
                    near(px, [color[0], color[1], 191, 255]),
                    "{api:?} frame {frame}: the {which} player shows {px:?}, not {color:?}"
                );
            }
        }
        // One that joins later shows the picture there is, not black until
        // the source sends another (a Spout sender that is paused).
        let mut late = make()?;
        let px = pixel(&render(&mut late, &scene, 6)?, 1, 1)?;
        assert!(
            near(px, [0, 255, 191, 255]),
            "{api:?}: the late one: {px:?}"
        );
    }
    Ok(())
}

/// A scene parked in the library's cache lets go of media chosen for it: the
/// camera closes when nothing shows it, chosen pictures leave video memory,
/// and the scene does not come back showing a choice since withdrawn (D1146).
#[test]
fn a_parked_player_lets_go_of_media_chosen_for_it() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = scene()?;
        let name = format!("Parked {api:?}");
        let capture = camera(&name);
        let mut player = ScenePlayer::new(gl, &caps, &scene, [SIZE, SIZE], Options::default())?;
        let empty = gl.live_objects();
        player.choose_media(Some(MediaRequest::for_path(
            strobe_scene::camera::path_for(&name),
        )));
        capture.put(picture(RED, RED));
        render(&mut player, &scene, 0)?;
        assert!(gl.live_objects() > empty, "{api:?}: the picture's texture");
        player.release_targets();
        assert_eq!(gl.live_objects(), empty, "{api:?}: and it is freed");
        assert!(
            player.media_is_scenes_own(),
            "{api:?}: the choice went with it: {:?}",
            player.media_request()
        );
        // The registry of this test's sources holds one clone beside ours, so
        // the player's is the only other that could keep the capture open.
        forget(&name);
        assert!(
            capture.retire_if_unshown(),
            "{api:?}: a parked scene still holds the camera open"
        );
        player.reallocate([SIZE, SIZE])?;
        let px = pixel(&render(&mut player, &scene, 1)?, 1, 1)?;
        assert!(near(px, [0, 0, 0, 255]), "{api:?}: no media again: {px:?}");
    }
    Ok(())
}

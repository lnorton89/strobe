// ============================================================================
// Module:       helper (integration test)
// Description:  The link helper's seam (G-15, D996): a program another
//               context linked and stored loads as a cache hit and renders
//               the same, the frame thread links nothing meanwhile, and any
//               failure of the helper builds the scene here, never blaming
//               it. The helper is a thread with its own headless context.
//
// Dependencies: anyhow; strobe-gfx (headless context, player, helper trait)
// ============================================================================

//! Link helper tests on headless GL (Mesa llvmpipe on CI, skipped where
//! there is no context unless `STROBE_REQUIRE_HEADLESS_GL` is set).

use anyhow::{Context, Result, anyhow};
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use strobe_gfx::gl::{FirstDraw, Format, Gl};
use strobe_gfx::helper::{self, Answer, LinkHelper, Reply, Request, Ticket};
use strobe_gfx::{
    Api, Blend, Caps, Compositor, FrameInputs, Headless, Mouse, Options, ScenePlayer,
};
use strobe_scene::SceneFolder;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::ControlBank;
use strobe_scene::scene::SceneDef;

const DIALECT: &str = "test";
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

fn folder(shader: &str) -> Result<SceneFolder> {
    Ok(SceneFolder {
        dir: PathBuf::from("."),
        def: SceneDef::parse("{}", "test")?,
        shader: shader.to_string(),
        pass_shaders: Vec::new(),
        script: None,
    })
}

const GOOD: &str = "vec4 renderMain() { return vec4(0.25, 0.5, 0.75, 1.0); }";

/// A scratch cache folder, removed when it goes.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("strobe-helper-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A folder that is already gone is as good as removed.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A helper that answers every request the same way and stores nothing.
struct Fixed(Answer);

impl LinkHelper for Fixed {
    fn submit(&self, _request: Request) -> Ticket {
        let (ticket, reply) = helper::ticket();
        reply.send(self.0);
        ticket
    }
}

/// A helper that has given up for the run.
struct GivenUp;

impl LinkHelper for GivenUp {
    fn submit(&self, _request: Request) -> Ticket {
        Ticket::lost()
    }

    fn available(&self) -> bool {
        false
    }
}

/// A helper that is a thread with a headless context of its own, linking
/// into the same cache folder, as the helper process does.
struct ThreadHelper {
    jobs: Sender<(Request, Reply)>,
}

impl ThreadHelper {
    fn start(api: Api, dir: PathBuf) -> Result<Option<Self>> {
        let (jobs, inbox) = channel::<(Request, Reply)>();
        let (ready, hello) = channel::<bool>();
        std::thread::spawn(move || {
            let Ok(headless) = Headless::new(api) else {
                // Nobody left to tell means the test stopped waiting.
                let _ = ready.send(false);
                return;
            };
            let gl: &Gl = headless.gl();
            gl.enable_program_cache(dir, DIALECT);
            // The test stopped waiting if this fails.
            let _ = ready.send(true);
            while let Ok((request, reply)) = inbox.recv() {
                let answer = match gl.link_for_cache(
                    &request.key,
                    &request.vertex,
                    &request.fragment,
                    request.first_draw,
                ) {
                    Ok(()) => Answer::Stored,
                    Err(_) => Answer::Failed,
                };
                reply.send(answer);
            }
        });
        Ok(hello.recv()?.then_some(Self { jobs }))
    }
}

impl LinkHelper for ThreadHelper {
    fn submit(&self, request: Request) -> Ticket {
        let (ticket, reply) = helper::ticket();
        if self.jobs.send((request, reply)).is_err() {
            return Ticket::lost();
        }
        ticket
    }
}

/// A context set up as the app does on a driver that links on the calling
/// thread: blocking, cache on in `dir`, helper mode, `helper` attached.
fn main_context(
    api: Api,
    dir: &std::path::Path,
    helper: std::rc::Rc<dyn LinkHelper>,
) -> Result<Option<Headless>> {
    let Some(mut headless) = context(api)? else {
        return Ok(None);
    };
    headless.gl_mut().force_blocking_compile();
    if !headless
        .gl()
        .enable_program_cache(dir.to_path_buf(), DIALECT)
    {
        strobe_gfx::skip::note(format_args!("{api:?}: no program binaries here"));
        return Ok(None);
    }
    headless.gl().set_helper_mode(true);
    headless.gl().attach_link_helper(helper);
    Ok(Some(headless))
}

/// Builds `scene` as a host's frame loop does (a poll, a short sleep, then
/// the finish) and renders a frame to pixels.
fn build_and_render(gl: &Gl, caps: &Caps, scene: &SceneFolder) -> Result<Vec<u8>> {
    let pending =
        strobe_gfx::ScenePlayer::begin(gl, caps, scene, [32, 18], Options::default(), &[])?;
    let started = std::time::Instant::now();
    while !pending.ready(gl) {
        anyhow::ensure!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "the helper never answered"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let mut player: ScenePlayer = pending.finish(gl, caps)?;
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
    Ok(player.read_output())
}

fn centre(pixels: &[u8]) -> Result<[u8; 3]> {
    let at = (9 * 32 + 16) * 4;
    let px = pixels
        .get(at..at + 3)
        .ok_or_else(|| anyhow!("readback too short"))?;
    Ok([px[0], px[1], px[2]])
}

fn near(a: u8, b: u8) -> bool {
    a.abs_diff(b) <= 2
}

#[test]
fn a_program_the_helper_stored_loads_as_a_hit_and_renders_the_same() -> Result<()> {
    for api in BOTH {
        let scratch = Scratch::new("hit")?;
        let Some(helper) = ThreadHelper::start(api, scratch.0.clone())? else {
            continue;
        };
        let Some(headless) = main_context(api, &scratch.0, std::rc::Rc::new(helper))? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let (compiles, links) = (gl.shader_compiles(), gl.program_links());
        let pixels = build_and_render(gl, &caps, &folder(GOOD)?)?;
        let px = centre(&pixels)?;
        assert!(
            near(px[0], 64) && near(px[1], 128) && near(px[2], 191),
            "{api:?}: the helper's program renders the scene, got {px:?}"
        );
        assert_eq!(
            (gl.shader_compiles(), gl.program_links()),
            (compiles, links),
            "{api:?}: the frame thread compiled and linked nothing"
        );
        let (hits, _, stores) = gl.program_cache_counts();
        assert!(hits >= 1, "{api:?}: the binary loaded as a cache hit");
        assert_eq!(stores, 0, "{api:?}: this context stored nothing");
    }
    Ok(())
}

#[test]
fn binaries_read_ahead_load_with_no_file_on_the_disk_and_a_miss_reads_no_file_either() -> Result<()>
{
    // D1131: a worker looks a scene's binaries up when it reads the scene;
    // the frame thread loads the program from the bytes it was handed, and
    // a program the worker found absent is not looked for again here.
    for api in BOTH {
        let scratch = Scratch::new("preread")?;
        let Some(helper) = ThreadHelper::start(api, scratch.0.clone())? else {
            continue;
        };
        let Some(headless) = main_context(api, &scratch.0, std::rc::Rc::new(helper))? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder(GOOD)?;
        let stored = build_and_render(gl, &caps, &scene)?;
        let cache = gl
            .program_cache()
            .ok_or_else(|| anyhow!("{api:?}: the cache is on"))?;
        let options = Options::default();
        let fragments = ScenePlayer::prepare_fragments(&scene, caps.dialect, &options)
            .ok_or_else(|| anyhow!("{api:?}: the passes share one source"))?;
        let found = ScenePlayer::prepare_binaries(&cache, caps.dialect, &fragments);
        assert!(
            found
                .iter()
                .all(|one| matches!(one, strobe_gfx::progcache::Preread::Found(_))),
            "{api:?}: the helper's binary is found by the worker's lookup, got {found:?}"
        );
        // The files go; only the bytes in hand remain.
        for entry in std::fs::read_dir(&scratch.0)? {
            std::fs::remove_file(entry?.path())?;
        }
        let (compiles, links) = (gl.shader_compiles(), gl.program_links());
        let hits_before = gl.program_cache_counts().0;
        let mut pending = ScenePlayer::begin_with(
            gl,
            &caps,
            &scene,
            [32, 18],
            Options::default(),
            &[],
            strobe_gfx::Handover {
                fragments: Some(fragments.clone()),
                binaries: Some(found),
                deferred: true,
            },
        )?;
        pending.resolve(gl, None)?;
        let mut player = pending.finish(gl, &caps)?;
        assert_eq!(
            (gl.shader_compiles(), gl.program_links()),
            (compiles, links),
            "{api:?}: nothing was compiled or linked here, and no helper was asked"
        );
        assert!(
            gl.program_cache_counts().0 > hits_before,
            "{api:?}: the bytes in hand loaded as a cache hit"
        );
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
        assert_eq!(
            player.read_output(),
            stored,
            "{api:?}: the program loaded from bytes in hand draws the same"
        );

        // A lookup that found nothing is believed: a binary that appears on
        // the disk afterwards is not read by the frame thread.
        let absent = vec![strobe_gfx::progcache::Preread::Absent];
        let key = cache.key(&strobe_scene::assemble::vertex(caps.dialect), &fragments[0]);
        let bytes = strobe_gfx::progcache::Binary {
            format: 1,
            bytes: vec![1, 2, 3],
        };
        assert!(
            cache.store(&key, &bytes),
            "{api:?}: a stand-in file is stored"
        );
        let misses = gl.program_cache_counts().1;
        let looked = gl.cached_program_with(
            &strobe_scene::assemble::vertex(caps.dialect),
            &fragments[0],
            absent.into_iter().next(),
        );
        assert!(
            matches!(looked, strobe_gfx::gl::CacheLookup::Miss(_)),
            "{api:?}: an absent lookup is a miss"
        );
        assert!(
            cache.load(&key).is_some(),
            "{api:?}: and the file was not opened (a refused binary would have deleted it)"
        );
        assert!(
            gl.program_cache_counts().1 > misses,
            "{api:?}: counted as a miss"
        );
    }
    Ok(())
}

#[test]
fn a_helper_that_fails_means_the_scene_is_built_here_and_not_stored() -> Result<()> {
    for api in BOTH {
        let scratch = Scratch::new("fail")?;
        let Some(headless) =
            main_context(api, &scratch.0, std::rc::Rc::new(Fixed(Answer::Failed)))?
        else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let links = gl.program_links();
        let pixels = build_and_render(gl, &caps, &folder(GOOD)?)?;
        let px = centre(&pixels)?;
        assert!(
            near(px[0], 64) && near(px[1], 128) && near(px[2], 191),
            "{api:?}: the scene renders the same, got {px:?}"
        );
        assert!(gl.program_links() > links, "{api:?}: it was built here");
        assert_eq!(
            gl.program_cache_counts().2,
            0,
            "{api:?}: a binary this context made is not stored in helper mode"
        );
    }
    Ok(())
}

#[test]
fn a_binary_the_helper_promised_and_did_not_store_is_built_from_source() -> Result<()> {
    for api in BOTH {
        let scratch = Scratch::new("missing")?;
        let Some(headless) =
            main_context(api, &scratch.0, std::rc::Rc::new(Fixed(Answer::Stored)))?
        else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let pixels = build_and_render(gl, &caps, &folder(GOOD)?)?;
        let px = centre(&pixels)?;
        assert!(
            near(px[0], 64) && near(px[1], 128) && near(px[2], 191),
            "{api:?}: a missing binary is a miss, not an error, got {px:?}"
        );
    }
    Ok(())
}

#[test]
fn a_shader_error_is_found_here_and_is_the_scenes_own() -> Result<()> {
    for api in BOTH {
        let scratch = Scratch::new("error")?;
        let Some(helper) = ThreadHelper::start(api, scratch.0.clone())? else {
            continue;
        };
        let Some(headless) = main_context(api, &scratch.0, std::rc::Rc::new(helper))? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scene = folder("vec4 renderMain() { return nonsense; }")?;
        let error = build_and_render(gl, &caps, &scene)
            .err()
            .ok_or_else(|| anyhow!("{api:?}: a broken shader must not load"))?;
        assert!(
            error.to_string().contains("nonsense"),
            "{api:?}: the error is the shader's own, got {error}"
        );
    }
    Ok(())
}

#[test]
fn a_ticket_dropped_before_the_helper_runs_is_seen_as_cancelled() -> Result<()> {
    let (ticket, reply) = helper::ticket();
    drop(ticket);
    assert!(
        reply.cancelled(),
        "the helper can skip a request nobody wants"
    );
    Ok(())
}

#[test]
fn a_custom_transition_the_helper_stored_mixes_like_one_built_here() -> Result<()> {
    const WIPE: &str = "vec4 transition(vec2 uv) {\n\
        return uv.x < progress ? getToColor(uv) : getFromColor(uv);\n\
    }";
    const RED: &str = "vec4 renderMain() { return vec4(1.0, 0.0, 0.0, 1.0); }";
    const BLUE: &str = "vec4 renderMain() { return vec4(0.0, 0.0, 1.0, 1.0); }";
    for api in BOTH {
        let scratch = Scratch::new("custom")?;
        let Some(helper) = ThreadHelper::start(api, scratch.0.clone())? else {
            continue;
        };
        let Some(headless) = main_context(api, &scratch.0, std::rc::Rc::new(helper))? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let size = [32, 18];
        let (red, blue) = (folder(RED)?, folder(BLUE)?);
        let mut a = ScenePlayer::new(gl, &caps, &red, size, Options::default())?;
        let mut b = ScenePlayer::new(gl, &caps, &blue, size, Options::default())?;
        for (player, scene) in [(&mut a, &red), (&mut b, &blue)] {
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
        }
        let mut compositor = Compositor::new(gl, &caps, size)?;
        let links = gl.program_links();
        let pending = compositor
            .start_custom(WIPE)
            .ok_or_else(|| anyhow!("{api:?}: the helper should take the transition"))?;
        let began = std::time::Instant::now();
        while !pending.ready() {
            anyhow::ensure!(
                began.elapsed() < std::time::Duration::from_secs(60),
                "the helper never finished the transition"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let wipe = compositor.finish_custom(pending)?;
        assert_eq!(
            gl.program_links(),
            links,
            "{api:?}: this thread linked nothing"
        );
        compositor.render(
            a.output_texture(),
            b.output_texture(),
            Blend::Custom(wipe),
            0.5,
        );
        let pixels = compositor.read_output();
        let at = |x: usize| -> Result<[u8; 3]> {
            let i = (9 * 32 + x) * 4;
            let px = pixels
                .get(i..i + 3)
                .ok_or_else(|| anyhow!("readback too short"))?;
            Ok([px[0], px[1], px[2]])
        };
        let (left, right) = (at(4)?, at(28)?);
        assert!(
            near(left[2], 255) && near(right[0], 255),
            "{api:?}: the wipe shows incoming left and outgoing right, got {left:?} {right:?}"
        );
    }
    Ok(())
}

#[test]
fn once_the_helper_is_off_for_the_run_this_thread_keeps_what_it_builds() -> Result<()> {
    for api in BOTH {
        let scratch = Scratch::new("given-up")?;
        let Some(headless) = main_context(api, &scratch.0, std::rc::Rc::new(GivenUp))? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        build_and_render(gl, &caps, &folder(GOOD)?)?;
        assert!(
            gl.program_cache_counts().2 > 0,
            "{api:?}: with no helper left, a binary built here is stored (D1057)"
        );
    }
    Ok(())
}

#[test]
fn the_helper_tag_keeps_its_binaries_apart_from_a_run_without_the_helper() -> Result<()> {
    use strobe_gfx::gl::CacheLookup;
    for api in BOTH {
        let scratch = Scratch::new("tag")?;
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let key = |helper: bool| -> Result<Option<String>> {
            let on = if helper {
                gl.enable_helper_program_cache(scratch.0.clone(), DIALECT)
            } else {
                gl.enable_program_cache(scratch.0.clone(), DIALECT)
            };
            if !on {
                return Ok(None);
            }
            match gl.cached_program("v", "f") {
                CacheLookup::Miss(key) => Ok(Some(key)),
                CacheLookup::Hit(_) | CacheLookup::Off => Err(anyhow!("nothing is stored yet")),
            }
        };
        let (Some(plain), Some(tagged)) = (key(false)?, key(true)?) else {
            continue;
        };
        assert_ne!(
            plain, tagged,
            "{api:?}: a run without the helper must not share the helper's entries (D1058)"
        );
    }
    Ok(())
}

#[test]
fn a_program_the_helper_refused_is_not_built_here_and_fails_the_load() -> Result<()> {
    for api in BOTH {
        let scratch = Scratch::new("refused")?;
        let Some(headless) =
            main_context(api, &scratch.0, std::rc::Rc::new(Fixed(Answer::Refused)))?
        else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let (compiles, links) = (gl.shader_compiles(), gl.program_links());
        let error = build_and_render(gl, &caps, &folder(GOOD)?)
            .err()
            .ok_or_else(|| anyhow!("{api:?}: a refused program must not load"))?;
        assert!(
            error.to_string().contains("crashed twice"),
            "{api:?}: the load says why, got {error}"
        );
        assert_eq!(
            (gl.shader_compiles(), gl.program_links()),
            (compiles, links),
            "{api:?}: nothing was compiled or linked on the frame thread"
        );
    }
    Ok(())
}

#[test]
fn a_link_that_never_ended_is_not_built_here_and_fails_the_load() -> Result<()> {
    for api in BOTH {
        let scratch = Scratch::new("timed-out")?;
        let Some(headless) =
            main_context(api, &scratch.0, std::rc::Rc::new(Fixed(Answer::TimedOut)))?
        else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let (compiles, links) = (gl.shader_compiles(), gl.program_links());
        let error = build_and_render(gl, &caps, &folder(GOOD)?)
            .err()
            .ok_or_else(|| anyhow!("{api:?}: a timed-out program must not load"))?;
        assert!(
            error
                .to_string()
                .contains("still compiling after two minutes"),
            "{api:?}: the load says why, got {error}"
        );
        assert_eq!(
            (gl.shader_compiles(), gl.program_links()),
            (compiles, links),
            "{api:?}: nothing was compiled or linked on the frame thread"
        );
    }
    Ok(())
}

#[test]
fn the_librarys_preparation_never_builds_on_the_frame_thread_when_the_helper_gives_nothing()
-> Result<()> {
    for answer in [
        Answer::Failed,
        Answer::TimedOut,
        Answer::Deferred,
        Answer::Stored, // promised, and nothing stored
    ] {
        for api in BOTH {
            let scratch = Scratch::new("background")?;
            let Some(headless) = main_context(api, &scratch.0, std::rc::Rc::new(Fixed(answer)))?
            else {
                continue;
            };
            let gl = headless.gl();
            let caps = Caps::from_info(gl.info());
            let (compiles, links) = (gl.shader_compiles(), gl.program_links());
            gl.link_in_background(true);
            let error = build_and_render(gl, &caps, &folder(GOOD)?)
                .err()
                .ok_or_else(|| anyhow!("{api:?}/{answer:?}: nothing was built, so no scene"))?;
            gl.link_in_background(false);
            assert!(
                matches!(
                    error.downcast_ref::<strobe_gfx::PlayerError>(),
                    Some(strobe_gfx::PlayerError::Deferred(_))
                ),
                "{api:?}/{answer:?}: skipped, not a broken scene, got {error}"
            );
            assert_eq!(
                (gl.shader_compiles(), gl.program_links()),
                (compiles, links),
                "{api:?}/{answer:?}: nothing was compiled or linked on the frame thread"
            );
        }
    }
    Ok(())
}

/// A helper that keeps what each request says it draws into, and fails it.
#[derive(Default)]
struct Asked(std::cell::RefCell<Vec<Option<Format>>>);

impl LinkHelper for Asked {
    fn submit(&self, request: Request) -> Ticket {
        self.0.borrow_mut().push(request.first_draw);
        let (ticket, reply) = helper::ticket();
        reply.send(Answer::Failed);
        ticket
    }
}

#[test]
fn a_helper_is_told_what_each_program_draws_into_where_a_first_draw_finishes_it() -> Result<()> {
    // D1178: only on a driver that compiles in the background, and in the
    // format the pass has.
    let mut scene = folder(
        "vec4 renderMain() { return PASSINDEX == 0 ? vec4(0.5) : vec4(texture(a, _uv).rgb, 1.0); }",
    )?;
    scene.def = SceneDef::parse(
        r#"{ "PASSES": [ {"TARGET": "a", "WIDTH": 8, "HEIGHT": 8, "FLOAT": true} ] }"#,
        "first-draw",
    )?;
    for api in BOTH {
        for blocking in [false, true] {
            let Some(mut headless) = context(api)? else {
                continue;
            };
            if blocking {
                headless.gl_mut().force_blocking_compile();
            }
            let gl = headless.gl();
            let caps = Caps::from_info(gl.info());
            let dir = Scratch::new(&format!("asked-{api:?}-{blocking}"))?;
            if !gl.enable_program_cache(dir.0.clone(), DIALECT) {
                strobe_gfx::skip::note(format_args!("{api:?}: no program binaries here"));
                continue;
            }
            let asked = std::rc::Rc::new(Asked::default());
            gl.attach_link_helper(asked.clone());
            let pending = strobe_gfx::ScenePlayer::begin(
                gl,
                &caps,
                &scene,
                [32, 18],
                Options::default(),
                &[],
            )?;
            assert!(
                pending.made_new(),
                "{api:?}: nothing of it was in the cache"
            );
            let expected = match gl.first_draw() {
                FirstDraw::Ready | FirstDraw::Settles => vec![None, None],
                FirstDraw::OwnProcess => vec![
                    Some(caps.pass_format(true, Options::default().float_precision, false)),
                    Some(Format::Rgba8),
                ],
            };
            assert_eq!(*asked.0.borrow(), expected, "{api:?}, blocking {blocking}");
            assert!(
                !blocking || gl.first_draw() == FirstDraw::Ready,
                "{api:?}: a driver that links on the calling thread is done then"
            );
        }
    }
    Ok(())
}

#[test]
fn a_scene_asked_for_settles_behind_a_live_picture_and_binaries_load_one_a_call() -> Result<()> {
    // D1178: ANGLE's driver goes on after the link without saying so. This
    // context stands in for it where it compiles in the background.
    let mut scene = folder(
        "vec4 renderMain() { return PASSINDEX == 0 ? vec4(0.5) : vec4(texture(a, _uv).rgb, 1.0); }",
    )?;
    scene.def = SceneDef::parse(
        r#"{ "PASSES": [ {"TARGET": "a", "WIDTH": 8, "HEIGHT": 8} ] }"#,
        "settle",
    )?;
    let Some(headless) = context(Api::Gles30)? else {
        return Ok(());
    };
    let gl = headless.gl();
    if gl.first_draw() != FirstDraw::Settles {
        strobe_gfx::skip::note(format_args!("this GLES context compiles in no background"));
        return Ok(());
    }
    let caps = Caps::from_info(gl.info());
    let dir = Scratch::new("settle")?;
    if !gl.enable_program_cache(dir.0.clone(), DIALECT) {
        strobe_gfx::skip::note(format_args!("no program binaries here"));
        return Ok(());
    }
    let begin = |deferred: bool| {
        ScenePlayer::begin_with(
            gl,
            &caps,
            &scene,
            [32, 18],
            Options::default(),
            &[],
            strobe_gfx::Handover {
                deferred,
                ..Default::default()
            },
        )
    };
    gl.picture_is_live(true);
    let began = std::time::Instant::now();
    let mut pending = begin(false)?;
    // The driver has all the time it needs to link; the settling is a second at
    // least, so it is a while even here.
    std::thread::sleep(std::time::Duration::from_millis(500));
    let mut taken = None;
    while !pending.ready_to_draw(gl, &caps, strobe_gfx::Settle::Asked) {
        if taken.is_none() && pending.build_time().is_some() {
            taken = Some(std::time::Instant::now());
        }
        anyhow::ensure!(began.elapsed().as_secs() < 60, "it never became ready");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    // The settle begins after the last program of the scene was taken, however
    // long ago it was linked.
    let build = pending.build_time().context("a program was not taken")?;
    let waited = taken.context("it did not wait once they were")?.elapsed();
    assert!(
        build.as_millis() >= 500,
        "taken after that sleep: {build:?}"
    );
    assert!(
        waited + std::time::Duration::from_millis(50) >= std::time::Duration::from_secs(1),
        "{waited:?} after a build of {build:?}"
    );
    pending.finish(gl, &caps)?;

    // Now both programs are in the cache: nothing is new, so nothing waits,
    // and a budgeted build takes one of them a call.
    let mut again = begin(true)?;
    let long = Some(std::time::Duration::from_secs(60));
    assert!(!again.resolve(gl, long)?, "one of the two");
    assert!(again.resolve(gl, long)?, "then the other");
    assert!(
        !again.made_new() && again.ready_to_draw(gl, &caps, strobe_gfx::Settle::Asked),
        "nothing to settle"
    );
    Ok(())
}

#[test]
fn a_helper_for_the_library_is_not_asked_for_what_somebody_waits_for() -> Result<()> {
    for api in BOTH {
        let dir = Scratch::new(&format!("library-only-{api:?}"))?;
        let Some(headless) = main_context(api, &dir.0, std::rc::Rc::new(Asked::default()))? else {
            continue;
        };
        let gl = headless.gl();
        assert!(gl.has_link_helper(), "{api:?}: everything, as on the T480");
        gl.helper_for_library_only(true);
        assert!(!gl.has_link_helper(), "{api:?}: built here");
        gl.link_in_background(true);
        assert!(gl.has_link_helper(), "{api:?}: but the library goes to it");
    }
    Ok(())
}

#[test]
fn a_first_draw_shades_nothing_so_a_shader_that_never_ends_returns() -> Result<()> {
    // D1178, and why D996 drew with nothing in the helper: a one-pixel draw
    // of a shader whose uniforms were not set hung the GPU. RENDERSIZE is 0
    // here, so a single fragment of this one would never end.
    let shader = "vec4 renderMain() {\n\
                      float x = 0.0;\n\
                      while (x < 1.0) { x += RENDERSIZE.x * 0.001; }\n\
                      return vec4(x);\n\
                  }\n";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let dir = Scratch::new(&format!("endless-{api:?}"))?;
        if !gl.enable_program_cache(dir.0.clone(), DIALECT) {
            strobe_gfx::skip::note(format_args!("{api:?}: no program binaries here"));
            continue;
        }
        let scene = folder(shader)?;
        let texts =
            strobe_gfx::ScenePlayer::prepare_fragments(&scene, caps.dialect, &Options::default())
                .ok_or_else(|| anyhow::anyhow!("no text"))?;
        let vertex = strobe_scene::assemble::vertex(caps.dialect);
        let cache = gl
            .program_cache()
            .ok_or_else(|| anyhow::anyhow!("no cache"))?;
        for text in &texts {
            let key = cache.key(&vertex, text);
            for format in [Format::Rgba8, Format::Rgba16f] {
                gl.link_for_cache(&key, &vertex, text, Some(format))
                    .map_err(anyhow::Error::msg)?;
            }
            assert!(cache.load(&key).is_some(), "{api:?}: and it is stored");
        }
        assert!(!gl.scissor_enabled(), "{api:?}: nothing of it is left set");
        assert_eq!(gl.error(), None, "{api:?}: no GL error");
    }
    Ok(())
}

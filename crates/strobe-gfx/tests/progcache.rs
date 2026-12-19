// ============================================================================
// Module:       progcache (integration test)
// Description:  The on-disk program cache against a real driver: a warm run
//               hits and draws the same frames, a damaged or refused binary
//               falls back to source, and a playing scene still asks the
//               driver nothing.
//
// Dependencies: anyhow; strobe-gfx (headless context, player, progcache),
//               strobe-scene
// ============================================================================

//! The program cache (G-14, D938) on headless GL.
//!
//! Where the driver offers no program binaries (or no headless EGL exists)
//! a test says so and passes, as `render.rs` does; CI's Linux job sets
//! `STROBE_REQUIRE_HEADLESS_GL`, which fails a missing context.

use anyhow::{Result, anyhow};
use std::path::{Path, PathBuf};
use strobe_gfx::progcache::{Binary, ProgramCache};
use strobe_gfx::{Api, Caps, FrameInputs, Headless, Mouse, Options, ScenePlayer};
use strobe_scene::SceneFolder;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::ControlBank;
use strobe_scene::scene::SceneDef;

const SCENE: &str = r#"{ "PASSES": [ {"TARGET": "buf"} ] }"#;
const SHADER: &str = r#"
    vec4 renderMain() {
        if (PASSINDEX == 0) { return vec4(_uv, 0.25, 1.0); }
        return vec4(texture(buf, _uv).rgb * vec3(0.5, 1.0, 0.75), 1.0);
    }"#;

/// A scratch folder removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("strobe-gfx-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scene() -> Result<SceneFolder> {
    Ok(SceneFolder {
        dir: PathBuf::from("."),
        def: SceneDef::parse(SCENE, "test")?,
        shader: SHADER.to_string(),
        pass_shaders: Vec::new(),
        script: None,
    })
}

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

/// Loads the scene, renders three frames and returns the output.
fn load_and_render(gl: &strobe_gfx::gl::Gl, caps: &Caps) -> Result<Vec<u8>> {
    let scene = scene()?;
    let controls = ControlBank::new(scene.def.controls.clone())?;
    let mut player = ScenePlayer::new(gl, caps, &scene, [48, 27], Options::default())?;
    let audio = vec![0.0; SCALARS.len()];
    let loaded = gl.state_queries();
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
    anyhow::ensure!(
        gl.state_queries() == loaded,
        "frames queried the driver with the cache on (D497)"
    );
    Ok(player.read_output())
}

fn cache_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|e| e == "spb"))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_warm_run_loads_from_the_cache_and_draws_the_same_frames() -> Result<()> {
    for api in [Api::DesktopCore33, Api::Gles30] {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scratch = Scratch::new("warm");
        if !gl.enable_program_cache(scratch.0.clone(), &format!("{:?}", caps.dialect)) {
            strobe_gfx::skip::note(format_args!("{api:?}: no program binaries here"));
            continue;
        }
        let cold = load_and_render(gl, &caps)?;
        let (hits, misses, stores) = gl.program_cache_counts();
        assert_eq!(hits, 0, "{api:?}: nothing to hit on a cold run");
        assert!(misses >= 2, "{api:?}: two programs missed, got {misses}");
        assert!(stores >= 1, "{api:?}: a good link was stored, got {stores}");
        assert!(
            !cache_files(&scratch.0).is_empty(),
            "{api:?}: files written"
        );

        let compiled = gl.shader_compiles();
        let warm = load_and_render(gl, &caps)?;
        let (hits_now, _, _) = gl.program_cache_counts();
        assert!(hits_now >= 2, "{api:?}: the warm run hit, got {hits_now}");
        assert_eq!(
            gl.shader_compiles() - compiled,
            1,
            "{api:?}: only the vertex stage compiled on a warm load"
        );
        assert_eq!(cold, warm, "{api:?}: the same frames from a cached program");
    }
    Ok(())
}

#[test]
fn a_damaged_or_refused_cache_file_falls_back_to_source_with_identical_frames() -> Result<()> {
    for api in [Api::DesktopCore33, Api::Gles30] {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let scratch = Scratch::new("damaged");
        if !gl.enable_program_cache(scratch.0.clone(), &format!("{:?}", caps.dialect)) {
            strobe_gfx::skip::note(format_args!("{api:?}: no program binaries here"));
            continue;
        }
        let cold = load_and_render(gl, &caps)?;

        // A flipped byte: the checksum catches it before the driver sees it.
        for path in cache_files(&scratch.0) {
            let mut bytes = std::fs::read(&path)?;
            let last = bytes.len() - 1;
            if let Some(byte) = bytes.get_mut(last) {
                *byte ^= 0xff;
            }
            std::fs::write(&path, bytes)?;
        }
        let (before, _, _) = gl.program_cache_counts();
        let after_damage = load_and_render(gl, &caps)?;
        let (hits, _, _) = gl.program_cache_counts();
        assert_eq!(hits, before, "{api:?}: a damaged file is no hit");
        assert_eq!(cold, after_damage, "{api:?}: source gave the same frames");

        // A well-formed file whose bytes the driver refuses.
        let driver = gl.info();
        let cache = ProgramCache::new(
            scratch.0.clone(),
            &driver.vendor,
            &driver.renderer,
            &driver.version,
            &format!("{:?}", caps.dialect),
        );
        for path in cache_files(&scratch.0) {
            let key = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .ok_or_else(|| anyhow!("a cache file with no name"))?
                .to_string();
            cache.store(
                &key,
                &Binary {
                    format: 0,
                    bytes: vec![0x5a; 256],
                },
            );
        }
        let after_refusal = load_and_render(gl, &caps)?;
        let (hits, _, _) = gl.program_cache_counts();
        assert_eq!(hits, before, "{api:?}: a refused binary is no hit");
        assert_eq!(cold, after_refusal, "{api:?}: source gave the same frames");
        assert_eq!(gl.error(), None, "{api:?}: no GL error left behind");
    }
    Ok(())
}

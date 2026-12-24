// ============================================================================
// Module:       show (integration test)
// Description:  A playlist played end to end on a headless GL context:
//               precompile, a failed scene skipped, warm-up, a crossfade
//               seen in the mixed frame, hold and next, and zero shader
//               compiles after the load, in both GL dialects.
//
// Dependencies: anyhow; strobe-app (Show, Session, AudioInput, Library);
//               strobe-gfx (headless context, compositor); strobe-playlist
// ============================================================================

//! The show against a real GLSL compiler.
//!
//! Four tiny scenes (red, green, blue, and one that does not compile) are
//! written to a temp library and a playlist over them is driven by hand at
//! 60 Hz. The point is the promise PLAN section 7.4 makes: **zero shader
//! compiles during playback**. The context's own counter
//! (`Gl::shader_compiles`) is read after the load and again after the whole
//! show has played, transitions and all.
//!
//! Without EGL these tests report a skip and pass, unless
//! `STROBE_REQUIRE_HEADLESS_GL` is set (CI's Linux job).

use anyhow::{Context, Result, anyhow};
use std::path::PathBuf;
use strobe_app::audio::AudioInput;
use strobe_app::library::{Entry, Library};
use strobe_app::session::Session;
use strobe_app::show::changeover::{self, Host};
use strobe_app::show::resume::ResumeWriter;
use strobe_app::show::{Env, Phase, Show, Step};
use strobe_gfx::{Api, Caps, Compositor, Headless, Mouse};
use strobe_playlist::{
    Command, Cue, DurationSpec, Playlist, ResumePoint, SceneRef, Section, TransitionSpec,
};

const SIZE: [i32; 2] = [32, 18];
const BOTH: [Api; 2] = [Api::DesktopCore33, Api::Gles30];
const DT: f32 = 1.0 / 60.0;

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

/// A library of solid-colour scenes in the temp directory, removed on drop.
struct TempLibrary {
    root: PathBuf,
    library: Library,
}

impl TempLibrary {
    fn new(tag: &str) -> Result<Self> {
        let root = std::env::temp_dir().join(format!("strobe-show-{}-{tag}", std::process::id()));
        let scenes: [(&str, &str); 4] = [
            (
                "red",
                "vec4 renderMain() { return vec4(1.0, 0.0, 0.0, 1.0); }",
            ),
            (
                "green",
                "vec4 renderMain() { return vec4(0.0, 1.0, 0.0, 1.0); }",
            ),
            (
                "blue",
                "vec4 renderMain() { return vec4(0.0, 0.0, 1.0, 1.0); }",
            ),
            ("broken", "vec4 renderMain() { return nonsense; }"),
        ];
        let mut entries = Vec::new();
        for (name, shader) in scenes {
            let dir = root.join(format!("{name}.synScene"));
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join("scene.json"), "{}")?;
            std::fs::write(dir.join("main.glsl"), shader)?;
            entries.push(Entry::new(name.to_string(), dir));
        }
        Ok(Self {
            library: Library {
                dir: root.clone(),
                folders: Vec::new(),
                entries,
            },
            root,
        })
    }
}

impl Drop for TempLibrary {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// red, broken, green (crossfade 1 s), blue (cut); 2 s each, play once.
fn playlist() -> Playlist {
    let mut playlist = Playlist::new("test show");
    playlist.defaults.duration = Some(DurationSpec::Seconds(2.0));
    let mut section = Section::new("all");
    let mut cue = |name: &str, transition: Option<TransitionSpec>| {
        let mut cue = Cue::new(SceneRef::Library(name.to_string()));
        cue.settings.transition = transition;
        section.cues.push(cue);
    };
    cue("red", None);
    cue("broken", None);
    cue("green", Some(TransitionSpec::crossfade(1.0)));
    cue("blue", Some(TransitionSpec::cut()));
    playlist.sections.push(section);
    playlist
}

/// Everything a show needs, and the way to run a frame of it.
struct Rig<'a> {
    gl: &'a strobe_gfx::gl::Gl,
    caps: Caps,
    active: Option<Session>,
    compositor: Compositor,
    audio: AudioInput,
    /// The wall clock's time of day, local seconds since midnight.
    seconds_of_day: f32,
    /// The day of October 2026 it is.
    day: f32,
}

impl<'a> Rig<'a> {
    fn new(headless: &'a Headless) -> Result<Self> {
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let compositor = Compositor::new(gl, &caps, SIZE)?;
        Ok(Self {
            gl,
            caps,
            active: None,
            compositor,
            audio: AudioInput::new(false),
            seconds_of_day: 0.0,
            day: 10.0,
        })
    }

    fn env(&mut self) -> Env<'_> {
        Env {
            gl: self.gl,
            caps: &self.caps,
            active: &mut self.active,
            compositor: &mut self.compositor,
            audio: &mut self.audio,
            full_size: SIZE,
            scale: 1.0,
            start_time: 0.0,
            mouse: Mouse::default(),
            date: [2026.0, 9.0, self.day, self.seconds_of_day],
            media: None,
        }
    }

    /// Compiles everything, one step per call, as the app does. A driver
    /// that compiles in the background answers `Waiting` until a scene is
    /// done (D859); the app paints between those calls, and this waits.
    fn load(&mut self, show: &mut Show) -> Result<()> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while std::time::Instant::now() < deadline {
            match show.compile_step(&mut self.env()) {
                Step::Done => return Ok(()),
                Step::Waiting => std::thread::sleep(std::time::Duration::from_millis(1)),
                Step::Finished(_) => {}
            }
        }
        Err(anyhow!("the precompile did not finish in 120 s"))
    }

    fn frame(&mut self, show: &mut Show) {
        let _ = show.frame(&mut self.env(), DT, DT);
    }

    fn centre_of_output(&self, show: &Show) -> Result<[u8; 3]> {
        self.centre_of(show.composited())
    }

    /// The middle pixel of what the output holds: the compositor's picture,
    /// or the active scene's own.
    fn centre_of(&self, composited: bool) -> Result<[u8; 3]> {
        let (pixels, [w, h]) = if composited {
            (self.compositor.read_output(), self.compositor.size())
        } else {
            let session = self
                .active
                .as_ref()
                .ok_or_else(|| anyhow!("nothing is playing"))?;
            (session.player.read_output(), session.player.render_size())
        };
        let offset = ((h / 2 * w + w / 2) * 4) as usize;
        let px = pixels
            .get(offset..offset + 3)
            .ok_or_else(|| anyhow!("readback too short"))?;
        Ok([px[0], px[1], px[2]])
    }
}

/// A driver that never says it has finished one scene's compile (D1164): the
/// show used to wait for it and never start.
#[test]
fn a_scene_whose_compile_never_completes_does_not_keep_the_show_from_starting() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        if !headless.gl().links_off_thread() {
            strobe_gfx::skip::note(format_args!("{api:?} compiles on the calling thread"));
            continue;
        }
        // The green scene's own line.
        headless.gl().withhold_completion(
            "renderMain() { return vec4(0.0, 1.0, 0.0, 1.0)",
            std::time::Duration::from_millis(200),
        );
        let library = TempLibrary::new(&format!("never-{api:?}"))?;
        let mut rig = Rig::new(&headless)?;
        let mut show = Show::new(None, playlist(), &library.library, None, None);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut passed_over = Vec::new();
        while show.phase() == Phase::Compiling {
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "{api:?}: the show is still waiting for green"
            );
            match show.compile_step(&mut rig.env()) {
                Step::Finished(report) => {
                    passed_over.extend(report.failure.map(|_| report.scene));
                }
                Step::Waiting => std::thread::sleep(std::time::Duration::from_millis(1)),
                Step::Done => {}
            }
        }
        assert_eq!(show.phase(), Phase::Ready, "{api:?}: the show starts");
        passed_over.sort();
        assert_eq!(
            passed_over,
            ["broken", "green"],
            "{api:?}: green is passed over, the scenes beside it are not"
        );
    }
    Ok(())
}

#[test]
fn a_playlist_plays_through_and_compiles_nothing_after_its_load() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let library = TempLibrary::new(&format!("play-{api:?}"))?;
        let mut rig = Rig::new(&headless)?;
        let mut show = Show::new(None, playlist(), &library.library, None, None);

        // Loading: nothing plays until every scene has been tried.
        assert_eq!(show.phase(), Phase::Compiling, "{api:?}: starts compiling");
        rig.load(&mut show)?;
        assert_eq!(show.phase(), Phase::Ready, "{api:?}: ready after the load");
        let progress = show.progress();
        assert_eq!(
            (progress.total, progress.failed),
            (4, 1),
            "{api:?}: four scenes to compile, the broken one failed"
        );
        assert!(
            show.cue_failure(1).is_some(),
            "{api:?}: the broken scene's cue knows why it cannot play"
        );
        let after_load = rig.gl.shader_compiles();

        // Play the whole show: 2 s + (skipped) + 2 s + 2 s = 6 s, plus slack.
        let mut order = Vec::new();
        let mut mixed = None;
        let mut warmed = false;
        for _ in 0..(8 * 60) {
            rig.frame(&mut show);
            let current = show.clock().current();
            if current.is_some() && order.last() != Some(&current) {
                order.push(current);
            }
            warmed |= show.warming_cue().is_some();
            if show.composited() && mixed.is_none() {
                let progress = show.clock().transition().map_or(0.0, |t| t.progress);
                if progress > 0.3 {
                    mixed = Some(rig.centre_of_output(&show)?);
                }
            }
        }
        assert_eq!(
            order,
            vec![Some(0), Some(2), Some(3)],
            "{api:?}: the broken cue was passed over"
        );
        assert!(
            warmed,
            "{api:?}: the next scene was warmed up before its cue"
        );
        let mix = mixed.ok_or_else(|| anyhow!("{api:?}: no transition frame was composited"))?;
        assert!(
            mix[0] > 20 && mix[1] > 20 && mix[2] == 0,
            "{api:?}: mid-crossfade the frame holds both red and green, got {mix:?}"
        );
        assert!(show.ended(), "{api:?}: the playlist ended");
        assert_eq!(
            rig.gl.shader_compiles(),
            after_load,
            "{api:?}: shader compiles happened during playback"
        );
        assert_eq!(show.runtime_compiles(), 0, "{api:?}: the show's own count");
        // The last cue (a cut to blue) is what stays on screen.
        let last = rig.centre_of_output(&show)?;
        assert!(
            last[2] > 250 && last[0] == 0 && last[1] == 0,
            "{api:?}: the last scene stays up, got {last:?}"
        );
        // Red and green went back to the cache, parked.
        assert_eq!(show.parked_count(), 2, "{api:?}: two scenes parked");
        if let Some(code) = rig.gl.error() {
            return Err(anyhow!("{api:?}: GL error 0x{code:x}"));
        }
        show.finish();
    }
    Ok(())
}

#[test]
fn hold_on_twice_leaves_the_show_held_and_hold_off_twice_leaves_it_running() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = TempLibrary::new("hold-pair")?;
    let mut rig = Rig::new(&headless)?;
    let mut show = Show::new(None, playlist(), &library.library, None, None);
    rig.load(&mut show)?;
    for _ in 0..30 {
        rig.frame(&mut show);
    }
    show.command(Command::Hold);
    show.command(Command::Hold);
    rig.frame(&mut show);
    assert!(show.clock().is_held(), "hold twice is still held (D941)");
    show.command(Command::Unhold);
    show.command(Command::Unhold);
    rig.frame(&mut show);
    assert!(!show.clock().is_held(), "release twice is still released");
    Ok(())
}

#[test]
fn hold_freezes_the_cue_and_next_goes_to_the_next_playable_one() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = TempLibrary::new("commands")?;
    let mut rig = Rig::new(&headless)?;
    let mut show = Show::new(None, playlist(), &library.library, None, None);
    rig.load(&mut show)?;
    for _ in 0..30 {
        rig.frame(&mut show);
    }
    assert_eq!(show.clock().current(), Some(0), "playing the first cue");

    show.command(Command::ToggleHold);
    rig.frame(&mut show);
    let frozen = show.clock().elapsed();
    for _ in 0..120 {
        rig.frame(&mut show);
    }
    assert!(show.clock().is_held(), "held");
    assert!(
        (show.clock().elapsed() - frozen).abs() < 1e-9,
        "a held cue's clock does not move"
    );
    show.command(Command::ToggleHold);

    show.command(Command::Next);
    rig.frame(&mut show);
    assert_eq!(
        show.clock().current(),
        Some(2),
        "next skips the cue whose scene failed"
    );
    let compiles = rig.gl.shader_compiles();
    show.command(Command::Extend(30.0));
    show.command(Command::RestartCue);
    show.command(Command::Previous);
    for _ in 0..60 {
        rig.frame(&mut show);
    }
    assert_eq!(
        rig.gl.shader_compiles(),
        compiles,
        "commands compile nothing either"
    );
    show.finish();
    Ok(())
}

#[test]
fn a_reloaded_playlist_compiles_only_what_is_new_and_keeps_its_place() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = TempLibrary::new("reload")?;
    let mut rig = Rig::new(&headless)?;
    let mut show = Show::new(None, playlist(), &library.library, None, None);
    rig.load(&mut show)?;
    for _ in 0..30 {
        rig.frame(&mut show);
    }
    let before = rig.gl.shader_compiles();

    // The same show with one more cue at the end, using a scene it has.
    let mut edited = playlist();
    if let Some(section) = edited.sections.first_mut() {
        section
            .cues
            .push(Cue::new(SceneRef::Library("red".to_string())));
    }
    show.replace_playlist(edited, &library.library);
    assert_eq!(show.phase(), Phase::Compiling, "back to loading");
    // Frames while it loads still advance the live scene (the app does that).
    rig.load(&mut show)?;
    assert_eq!(
        rig.gl.shader_compiles(),
        before,
        "nothing was compiled again: every scene was already there"
    );
    rig.frame(&mut show);
    assert_eq!(
        show.clock().current(),
        Some(0),
        "the show is back on the cue it was on"
    );
    show.finish();
    Ok(())
}

#[test]
fn an_anchored_show_starts_when_the_corrected_wall_clock_says_so() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = TempLibrary::new("anchor-clock")?;
    let mut rig = Rig::new(&headless)?;
    let mut playlist = Playlist::new("tonight");
    playlist.anchor = strobe_playlist::WallClockAnchor::from_hm(22, 0);
    let mut section = Section::new("all");
    section
        .cues
        .push(cue_of("red", 60.0, TransitionSpec::cut()));
    section
        .cues
        .push(cue_of("green", 60.0, TransitionSpec::cut()));
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist, &library.library, None, None);
    // The venue PC's clock is two hours slow: it says 20:00 at 21:59:58.
    rig.seconds_of_day = 20.0 * 3600.0;
    rig.load(&mut show)?;
    let wait = show
        .waiting_for_anchor()
        .ok_or_else(|| anyhow!("the show should wait for 22:00"))?;
    assert!(
        (wait - 7200.0).abs() < 1.0,
        "two hours by the slow clock: {wait}"
    );
    for _ in 0..10 {
        rig.frame(&mut show);
    }
    // The clock is put right (a time zone fixed, a time sync).
    rig.seconds_of_day = 22.0 * 3600.0 - 2.0;
    for _ in 0..(3 * 60) {
        rig.frame(&mut show);
        rig.seconds_of_day += DT;
    }
    assert_eq!(
        show.waiting_for_anchor(),
        None,
        "22:00 by the corrected clock has come"
    );
    assert_eq!(show.clock().current(), Some(0), "and the show is on");
    show.finish();
    Ok(())
}

#[test]
fn saving_the_file_unchanged_mid_crossfade_leaves_the_crossfade_alone() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = TempLibrary::new("same-save")?;
    let mut rig = Rig::new(&headless)?;
    let mut playlist = Playlist::new("same save");
    let mut section = Section::new("all");
    section
        .cues
        .push(cue_of("red", 2.0, TransitionSpec::crossfade(1.0)));
    section
        .cues
        .push(cue_of("green", 2.0, TransitionSpec::crossfade(1.0)));
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist.clone(), &library.library, None, None);
    rig.load(&mut show)?;
    // 2.3 s: 0.3 s into the crossfade to green.
    for _ in 0..138 {
        rig.frame(&mut show);
    }
    let fading = show
        .clock()
        .transition()
        .ok_or_else(|| anyhow!("no crossfade under way"))?;
    assert!(show.composited(), "the output is the mix");

    // The operator presses Ctrl+S in the editor; the file reads back the same.
    show.replace_playlist(playlist, &library.library);
    assert_eq!(show.phase(), Phase::Ready, "nothing to reload");
    rig.frame(&mut show);
    let still = show
        .clock()
        .transition()
        .ok_or_else(|| anyhow!("the crossfade was cut short"))?;
    assert_eq!(still.id, fading.id, "the same crossfade");
    assert!(still.progress > fading.progress, "and it runs on");
    assert!(show.composited(), "the output is still the mix");
    show.finish();
    Ok(())
}

#[test]
fn scenes_kept_apart_are_cut_between_and_others_still_fade() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = TempLibrary::new("kept-apart")?;
    for (pair, fades) in [(("green", "red"), false), (("blue", "red"), true)] {
        let mut rig = Rig::new(&headless)?;
        let mut playlist = Playlist::new("apart");
        let mut section = Section::new("all");
        for scene in ["red", "green"] {
            section
                .cues
                .push(cue_of(scene, 2.0, TransitionSpec::crossfade(1.0)));
        }
        playlist.sections.push(section);
        let mut show = Show::new(None, playlist, &library.library, None, None);
        show.keep_apart(&[(pair.0.to_string(), pair.1.to_string())]);
        rig.load(&mut show)?;
        // 2.3 s: 0.3 s into the crossfade from red to green.
        for _ in 0..138 {
            rig.frame(&mut show);
        }
        assert_eq!(
            show.clock().current(),
            Some(1),
            "{pair:?}: the clock goes on as it would have"
        );
        assert_eq!(show.composited(), fades, "{pair:?}: a fade or a cut");
        assert_eq!(
            show.fading_out().map(|(name, _)| name),
            fades.then_some("red"),
            "{pair:?}: the old scene is drawn only while it fades"
        );
        if !fades {
            let px = rig.centre_of_output(&show)?;
            assert!(is_colour(px, [0, 255, 0]), "green alone at once: {px:?}");
        }
        show.finish();
    }
    Ok(())
}

/// One scene, `tint`, whose red channel is its `amount` control, with a
/// `default` preset (0.5) and a `full` preset (1.0).
fn preset_library(tag: &str) -> Result<TempLibrary> {
    let root = std::env::temp_dir().join(format!("strobe-show-{}-{tag}", std::process::id()));
    let dir = root.join("tint.synScene");
    std::fs::create_dir_all(dir.join("presets"))?;
    std::fs::write(
        dir.join("scene.json"),
        r#"{ "CONTROLS": [ { "NAME": "amount", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.0 } ] }"#,
    )?;
    std::fs::write(
        dir.join("main.glsl"),
        "vec4 renderMain() { return vec4(amount, 0.0, 0.0, 1.0); }",
    )?;
    std::fs::write(
        dir.join("presets/default.json"),
        r#"{ "name": "default", "scene": { "amount": 0.5 } }"#,
    )?;
    std::fs::write(
        dir.join("presets/full.json"),
        r#"{ "name": "full", "scene": { "amount": 1.0 } }"#,
    )?;
    Ok(TempLibrary {
        library: Library {
            dir: root.clone(),
            folders: Vec::new(),
            entries: vec![Entry::new("tint".to_string(), dir)],
        },
        root,
    })
}

fn amount(rig: &Rig<'_>) -> Result<f32> {
    let session = rig
        .active
        .as_ref()
        .ok_or_else(|| anyhow!("nothing is playing"))?;
    let index = session
        .controls
        .find("amount")
        .ok_or_else(|| anyhow!("no amount control"))?;
    session
        .controls
        .target(index)
        .map(|values| values[0])
        .ok_or_else(|| anyhow!("no target"))
}

#[test]
fn a_cues_preset_is_applied_when_the_cue_starts_and_an_override_beats_it() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let library = preset_library(&format!("presets-{api:?}"))?;
        let mut rig = Rig::new(&headless)?;
        let mut playlist = Playlist::new("presets");
        playlist.defaults.duration = Some(DurationSpec::Seconds(1.0));
        let mut section = Section::new("all");
        // 1: the scene's own default preset (no preset named);
        // 2: the cue's `full` preset;
        // 3: `full`, but the cue's explicit override says 0.25;
        // 4: a preset that does not exist (warned, plays on the defaults).
        let mut cue = Cue::new(SceneRef::Library("tint".to_string()));
        section.cues.push(cue.clone());
        cue.preset = Some("full".to_string());
        section.cues.push(cue.clone());
        cue.overrides.insert(
            "amount".to_string(),
            strobe_playlist::ControlValue::Float(0.25),
        );
        section.cues.push(cue.clone());
        cue.preset = Some("missing".to_string());
        cue.overrides.clear();
        section.cues.push(cue);
        playlist.sections.push(section);

        let mut show = Show::new(None, playlist, &library.library, None, None);
        rig.load(&mut show)?;
        let after_load = rig.gl.shader_compiles();
        let mut seen: Vec<(usize, f32)> = Vec::new();
        for _ in 0..(5 * 60) {
            rig.frame(&mut show);
            if let Some(current) = show.clock().current()
                && !seen.iter().any(|(cue, _)| *cue == current)
            {
                // The first frame of a cue, after its settings were applied.
                seen.push((current, amount(&rig)?));
            }
        }
        let by_cue = |index: usize| seen.iter().find(|(cue, _)| *cue == index).map(|(_, a)| *a);
        let close = |a: Option<f32>, b: f32| a.is_some_and(|a| (a - b).abs() < 1e-4);
        assert!(
            close(by_cue(0), 0.5),
            "{api:?}: a cue with no preset starts from the scene's default preset: {seen:?}"
        );
        assert!(
            close(by_cue(1), 1.0),
            "{api:?}: the cue's preset is applied: {seen:?}"
        );
        assert!(
            close(by_cue(2), 0.25),
            "{api:?}: an explicit override beats the preset: {seen:?}"
        );
        assert!(
            close(by_cue(3), 0.5),
            "{api:?}: a preset that is not there falls back to the default preset: {seen:?}"
        );
        assert_eq!(
            rig.gl.shader_compiles(),
            after_load,
            "{api:?}: applying presets compiles nothing"
        );
        show.finish();
    }
    Ok(())
}

/// The live session's meta value `name`, as a target.
fn meta(rig: &Rig<'_>, name: &str) -> Result<f32> {
    let session = rig
        .active
        .as_ref()
        .ok_or_else(|| anyhow!("nothing is playing"))?;
    let index = session
        .meta
        .find(name)
        .ok_or_else(|| anyhow!("no meta `{name}`"))?;
    session
        .meta
        .target(index)
        .map(|values| values[0])
        .ok_or_else(|| anyhow!("no target"))
}

#[test]
fn the_operators_output_settings_carry_across_cues_under_a_cues_own_meta() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let library = TempLibrary::new(&format!("meta-{api:?}"))?;
        let mut rig = Rig::new(&headless)?;
        let mut playlist = Playlist::new("meta");
        playlist.defaults.duration = Some(DurationSpec::Seconds(1.0));
        let mut section = Section::new("all");
        section
            .cues
            .push(Cue::new(SceneRef::Library("red".to_string())));
        let mut green = Cue::new(SceneRef::Library("green".to_string()));
        green.settings.transition = Some(TransitionSpec::cut());
        section.cues.push(green);
        // The third cue sets its own hue; master still carries. Not 0.5,
        // which is hue's neutral default since D578: a value equal to the
        // default reads as unset and the carried one would win.
        let mut blue = Cue::new(SceneRef::Library("blue".to_string()));
        blue.settings.transition = Some(TransitionSpec::cut());
        let mut values = std::collections::BTreeMap::new();
        values.insert("hue".to_string(), strobe_playlist::ControlValue::Float(0.7));
        blue.settings.meta = Some(strobe_playlist::MetaOverrides { values });
        section.cues.push(blue);
        playlist.sections.push(section);

        let mut show = Show::new(None, playlist, &library.library, None, None);
        rig.load(&mut show)?;
        rig.frame(&mut show);
        // The operator fades the output out and shifts the hue during cue 1.
        if let Some(session) = rig.active.as_mut() {
            for (name, value) in [("master", 0.0), ("hue", 0.25)] {
                let index = session
                    .meta
                    .find(name)
                    .ok_or_else(|| anyhow!("no meta `{name}`"))?;
                session.meta.set(index, None, &[value]);
            }
        }
        let mut seen: Vec<(usize, f32, f32)> = Vec::new();
        for _ in 0..(4 * 60) {
            rig.frame(&mut show);
            if let Some(current) = show.clock().current()
                && !seen.iter().any(|(cue, ..)| *cue == current)
            {
                seen.push((current, meta(&rig, "master")?, meta(&rig, "hue")?));
            }
        }
        let cue = |index: usize| seen.iter().find(|(c, ..)| *c == index).copied();
        assert_eq!(
            cue(1),
            Some((1, 0.0, 0.25)),
            "{api:?}: the next scene keeps master and hue: {seen:?}"
        );
        assert_eq!(
            cue(2),
            Some((2, 0.0, 0.7)),
            "{api:?}: a cue's own meta wins, the rest carries: {seen:?}"
        );
        show.finish();
    }
    Ok(())
}

/// A library with one scene, `pic`, that shows `syn_Media` and names
/// `own.png` as its own; `chosen.png` sits beside it for a cue to name.
fn media_library(tag: &str) -> Result<TempLibrary> {
    let root = std::env::temp_dir().join(format!("strobe-show-{}-{tag}", std::process::id()));
    let dir = root.join("pic.synScene");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("scene.json"), r#"{ "MEDIA": "own.png" }"#)?;
    std::fs::write(
        dir.join("main.glsl"),
        "vec4 renderMain() { return texture(syn_Media, _uv); }",
    )?;
    image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])).save(dir.join("own.png"))?;
    image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 255, 0, 255]))
        .save(root.join("chosen.png"))?;
    // A preset whose media channel names a picture inside the scene (D223).
    image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255])).save(dir.join("alt.png"))?;
    std::fs::create_dir_all(dir.join("presets"))?;
    std::fs::write(
        dir.join("presets/alt.json"),
        r#"{ "name": "alt", "channels": { "scene": true, "meta": true, "media": true }, "media": "alt.png" }"#,
    )?;
    Ok(TempLibrary {
        library: Library {
            dir: root.clone(),
            folders: Vec::new(),
            entries: vec![Entry::new("pic".to_string(), dir)],
        },
        root,
    })
}

#[test]
fn a_cues_media_replaces_the_scenes_own_and_the_next_cue_gets_it_back() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let library = media_library(&format!("media-{api:?}"))?;
        let chosen = library.root.join("chosen.png");
        let mut rig = Rig::new(&headless)?;
        let mut playlist = Playlist::new("media");
        playlist.defaults.duration = Some(DurationSpec::Seconds(1.0));
        let mut section = Section::new("all");
        // 1: the scene's own; 2: the cue's; 3: the scene's own again; 4: the
        // cue's preset's (D223); 5: the cue's media beats its preset's. The
        // same scene throughout, so later cues restart the live session.
        let cue = Cue::new(SceneRef::Library("pic".to_string()));
        section.cues.push(cue.clone());
        let mut named = cue.clone();
        named.media = Some(chosen.clone());
        section.cues.push(named.clone());
        section.cues.push(cue.clone());
        let mut preset = cue;
        preset.preset = Some("alt".to_string());
        section.cues.push(preset.clone());
        preset.media = Some(chosen.clone());
        section.cues.push(preset);
        playlist.sections.push(section);

        let mut show = Show::new(None, playlist, &library.library, None, None);
        rig.load(&mut show)?;
        let after_load = rig.gl.shader_compiles();
        let mut seen: Vec<(usize, Option<PathBuf>)> = Vec::new();
        for _ in 0..(6 * 60) {
            rig.frame(&mut show);
            if let Some(current) = show.clock().current()
                && !seen.iter().any(|(cue, _)| *cue == current)
            {
                let showing = rig
                    .active
                    .as_ref()
                    .and_then(|session| session.player.media_request())
                    .map(|request| request.path.clone());
                seen.push((current, showing));
            }
        }
        let by_cue = |index: usize| {
            seen.iter()
                .find(|(cue, _)| *cue == index)
                .and_then(|(_, path)| path.clone())
        };
        let own = library.library.entries[0].dir.join("own.png");
        assert_eq!(
            by_cue(0),
            Some(own.clone()),
            "{api:?}: the scene's own first: {seen:?}"
        );
        assert_eq!(
            by_cue(1),
            Some(chosen.clone()),
            "{api:?}: then the cue's: {seen:?}"
        );
        assert_eq!(
            by_cue(2),
            Some(own),
            "{api:?}: then the scene's own again: {seen:?}"
        );
        let alt = library.library.entries[0].dir.join("alt.png");
        assert_eq!(by_cue(3), Some(alt), "{api:?}: then the preset's: {seen:?}");
        assert_eq!(
            by_cue(4),
            Some(chosen),
            "{api:?}: and the cue's beats its preset's: {seen:?}"
        );
        assert_eq!(
            rig.gl.shader_compiles(),
            after_load,
            "{api:?}: changing media compiles nothing"
        );
        show.finish();
    }
    Ok(())
}

/// A library of the given `(name, scene.json, main.glsl)` scenes.
fn library_of(tag: &str, scenes: &[(&str, &str, &str)]) -> Result<TempLibrary> {
    let root = std::env::temp_dir().join(format!("strobe-show-{}-{tag}", std::process::id()));
    let mut entries = Vec::new();
    for (name, json, shader) in scenes {
        let dir = root.join(format!("{name}.synScene"));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("scene.json"), json)?;
        std::fs::write(dir.join("main.glsl"), shader)?;
        entries.push(Entry::new((*name).to_string(), dir));
    }
    Ok(TempLibrary {
        library: Library {
            dir: root.clone(),
            folders: Vec::new(),
            entries,
        },
        root,
    })
}

/// A 1x1 double-buffered counter (a literal-size pass, which a resize
/// keeps, D287) shown in red as the count over [`COUNT_SCALE`].
const COUNTER_JSON: &str = r#"{ "PASSES": [
    {"TARGET": "count", "DOUBLE_BUFFER": true, "WIDTH": 1, "HEIGHT": 1,
     "FLOAT": true, "FULL_PRECISION": true, "FILTER": "nearest"} ] }"#;
const COUNTER_SHADER: &str = "vec4 renderMain() {\n\
    if (PASSINDEX == 0) { return texture(count, vec2(0.5)) + vec4(1.0, 0.0, 0.0, 0.0); }\n\
    return vec4(texture(count, vec2(0.5)).r / 400.0, 0.0, 0.0, 1.0); }";
const COUNT_SCALE: f32 = 400.0;

/// One slider, `amount`, shown as the red channel.
const AMOUNT_JSON: &str = r#"{ "CONTROLS": [ { "NAME": "amount", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.0 } ] }"#;
const AMOUNT_SHADER: &str = "vec4 renderMain() { return vec4(amount, 0.0, 0.0, 1.0); }";
const RED_SHADER: &str = "vec4 renderMain() { return vec4(1.0, 0.0, 0.0, 1.0); }";
const GREEN_SHADER: &str = "vec4 renderMain() { return vec4(0.0, 1.0, 0.0, 1.0); }";

/// The live scene's own frame (not the mix), centre pixel.
fn live_centre(rig: &Rig<'_>) -> Result<[u8; 3]> {
    let session = rig
        .active
        .as_ref()
        .ok_or_else(|| anyhow!("nothing is playing"))?;
    let pixels = session.player.read_output();
    let [w, h] = session.player.render_size();
    let offset = ((h / 2 * w + w / 2) * 4) as usize;
    let px = pixels
        .get(offset..offset + 3)
        .ok_or_else(|| anyhow!("readback too short"))?;
    Ok([px[0], px[1], px[2]])
}

fn cue_of(scene: &str, seconds: f64, transition: TransitionSpec) -> Cue {
    let mut cue = Cue::new(SceneRef::Library(scene.to_string()));
    cue.settings.duration = Some(DurationSpec::Seconds(seconds));
    cue.settings.transition = Some(transition);
    cue
}

fn with_amount(mut cue: Cue, amount: f32) -> Cue {
    cue.overrides.insert(
        "amount".to_string(),
        strobe_playlist::ControlValue::Float(amount),
    );
    cue
}

#[test]
fn a_scene_cued_again_starts_fresh_rather_than_from_its_last_cues_buffers() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let library = library_of(
            &format!("recue-{api:?}"),
            &[
                ("counter", COUNTER_JSON, COUNTER_SHADER),
                ("red", "{}", RED_SHADER),
            ],
        )?;
        let mut rig = Rig::new(&headless)?;
        let mut playlist = Playlist::new("recue");
        let mut section = Section::new("all");
        section
            .cues
            .push(cue_of("counter", 3.0, TransitionSpec::cut()));
        section.cues.push(cue_of("red", 3.0, TransitionSpec::cut()));
        section
            .cues
            .push(cue_of("counter", 3.0, TransitionSpec::cut()));
        playlist.sections.push(section);
        let mut show = Show::new(None, playlist, &library.library, None, None);
        rig.load(&mut show)?;
        let count = |rig: &Rig<'_>| -> Result<f32> {
            Ok(f32::from(live_centre(rig)?[0]) / 255.0 * COUNT_SCALE)
        };
        let mut end_of_first = None;
        let mut start_of_third = None;
        for _ in 0..(8 * 60) {
            rig.frame(&mut show);
            match show.clock().current() {
                Some(0) => end_of_first = Some(count(&rig)?),
                Some(2) if start_of_third.is_none() => start_of_third = Some(count(&rig)?),
                _ => {}
            }
        }
        let (Some(first), Some(third)) = (end_of_first, start_of_third) else {
            return Err(anyhow!("{api:?}: the counter cues did not both play"));
        };
        // The third cue's counter has run only through its warm-up (the
        // two seconds before it starts, about 120 frames); one that carried
        // the first cue's buffers would read about 180 more.
        assert!(
            third < first,
            "{api:?}: a re-cued scene starts its passes over: the first cue ended at \
             {first:.0}, the third began at {third:.0}"
        );
        show.finish();
    }
    Ok(())
}

/// A script that counts its own frames and shows the count in red, over
/// [`COUNT_SCALE`].
const SCRIPT_COUNTER: &str = "var frames = 0;\n\
    function setup() { setUniform('frames', 0); }\n\
    function update() { frames++; setUniform('frames', frames); }\n";
const SCRIPT_COUNTER_SHADER: &str =
    "vec4 renderMain() { return vec4(frames / 400.0, 0.0, 0.0, 1.0); }";

#[test]
fn a_scene_cued_again_starts_its_script_fresh_too() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let library = library_of(
            &format!("recue-script-{api:?}"),
            &[
                ("scripted", "{}", SCRIPT_COUNTER_SHADER),
                ("red", "{}", RED_SHADER),
            ],
        )?;
        std::fs::write(
            library.root.join("scripted.synScene").join("script.js"),
            SCRIPT_COUNTER,
        )?;
        let mut rig = Rig::new(&headless)?;
        let mut playlist = Playlist::new("recue-script");
        let mut section = Section::new("all");
        for scene in ["scripted", "red", "scripted"] {
            section.cues.push(cue_of(scene, 3.0, TransitionSpec::cut()));
        }
        playlist.sections.push(section);
        let mut show = Show::new(None, playlist, &library.library, None, None);
        rig.load(&mut show)?;
        let compiles = rig.gl.shader_compiles();
        let count = |rig: &Rig<'_>| -> Result<f32> {
            Ok(f32::from(live_centre(rig)?[0]) / 255.0 * COUNT_SCALE)
        };
        let mut end_of_first = None;
        let mut start_of_third = None;
        for _ in 0..(8 * 60) {
            rig.frame(&mut show);
            match show.clock().current() {
                Some(0) => end_of_first = Some(count(&rig)?),
                Some(2) if start_of_third.is_none() => start_of_third = Some(count(&rig)?),
                _ => {}
            }
        }
        let (Some(first), Some(third)) = (end_of_first, start_of_third) else {
            return Err(anyhow!("{api:?}: the scripted cues did not both play"));
        };
        assert!(
            third > 60.0,
            "{api:?}: the restarted script still reaches its uniform, counted {third:.0}"
        );
        assert_eq!(
            rig.gl.shader_compiles(),
            compiles,
            "{api:?}: starting the script over compiled nothing"
        );
        // As with the passes (D297): the third cue's script has run only
        // through its warm-up, about 120 frames. One that carried the first
        // cue's state would count on from about 300.
        assert!(
            third < first,
            "{api:?}: a re-cued scene's script starts over: the first cue ended at \
             {first:.0} frames, the third began at {third:.0}"
        );
        show.finish();
    }
    Ok(())
}

#[test]
fn a_cues_overrides_reach_the_picture_every_time_its_scene_plays() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let library = library_of(
            &format!("repeat-{api:?}"),
            &[
                ("tint", AMOUNT_JSON, AMOUNT_SHADER),
                ("red", "{}", RED_SHADER),
            ],
        )?;
        let mut rig = Rig::new(&headless)?;
        let mut playlist = Playlist::new("repeats");
        let mut section = Section::new("all");
        let fade = TransitionSpec::crossfade(0.5);
        // The same scene three times, once after another scene and once
        // straight after itself, each with its own value.
        section
            .cues
            .push(with_amount(cue_of("tint", 2.0, fade.clone()), 0.2));
        section.cues.push(cue_of("red", 2.0, fade.clone()));
        section
            .cues
            .push(with_amount(cue_of("tint", 2.0, fade.clone()), 0.8));
        section
            .cues
            .push(with_amount(cue_of("tint", 2.0, fade), 0.4));
        playlist.sections.push(section);
        let mut show = Show::new(None, playlist, &library.library, None, None);
        rig.load(&mut show)?;
        let mut last = [None; 4];
        for _ in 0..(9 * 60) {
            rig.frame(&mut show);
            if let Some(current) = show.clock().current()
                && let Some(slot) = last.get_mut(current)
            {
                *slot = Some(live_centre(&rig)?[0]);
            }
        }
        let expected = [51_u8, 255, 204, 102];
        for (index, (seen, want)) in last.iter().zip(expected).enumerate() {
            let Some(seen) = seen else {
                return Err(anyhow!("{api:?}: cue {index} never played"));
            };
            assert!(
                seen.abs_diff(want) <= 2,
                "{api:?}: cue {index} ends drawing red {seen}, its override says {want}: {last:?}"
            );
        }
        show.finish();
    }
    Ok(())
}

#[test]
fn jumping_to_a_cue_whose_scene_is_warming_for_another_cue_applies_its_own_overrides() -> Result<()>
{
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = library_of(
        "jump-warm",
        &[
            ("tint", AMOUNT_JSON, AMOUNT_SHADER),
            ("red", "{}", RED_SHADER),
            ("green", "{}", GREEN_SHADER),
        ],
    )?;
    let mut rig = Rig::new(&headless)?;
    let mut playlist = Playlist::new("jump");
    let mut section = Section::new("all");
    let cut = TransitionSpec::cut();
    section.cues.push(cue_of("red", 3.0, cut.clone()));
    section
        .cues
        .push(with_amount(cue_of("tint", 3.0, cut.clone()), 0.8));
    section.cues.push(cue_of("green", 3.0, cut.clone()));
    section
        .cues
        .push(with_amount(cue_of("tint", 3.0, cut), 0.2));
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.load(&mut show)?;
    // 1.5 s into the first cue the second (tint at 0.8) is warming.
    for _ in 0..90 {
        rig.frame(&mut show);
    }
    assert_eq!(show.warming_cue(), Some(1), "cue 2 is warming");
    // The operator jumps to cue 4: the same scene, another value.
    show.command(Command::JumpTo(3));
    for _ in 0..3 {
        rig.frame(&mut show);
    }
    assert_eq!(show.clock().current(), Some(3), "on cue 4");
    let value = amount(&rig)?;
    assert!(
        (value - 0.2).abs() < 1e-4,
        "cue 4 plays with its own override (0.2), not the warmed cue's: {value}"
    );
    show.finish();
    Ok(())
}

#[test]
fn saving_the_playlist_leaves_the_live_scene_alone_unless_its_cue_changed() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = library_of(
        "reload-live",
        &[
            ("tint", AMOUNT_JSON, AMOUNT_SHADER),
            ("red", "{}", RED_SHADER),
        ],
    )?;
    let mut rig = Rig::new(&headless)?;
    let edited = |live_amount: f32, last: &str| {
        let mut playlist = Playlist::new("reload");
        let mut section = Section::new("all");
        section.cues.push(with_amount(
            cue_of("tint", 30.0, TransitionSpec::cut()),
            live_amount,
        ));
        section.cues.push(cue_of(last, 30.0, TransitionSpec::cut()));
        playlist.sections.push(section);
        playlist
    };
    let mut show = Show::new(None, edited(0.2, "red"), &library.library, None, None);
    rig.load(&mut show)?;
    for _ in 0..120 {
        rig.frame(&mut show);
    }
    // The operator nudges the live scene.
    if let Some(session) = rig.active.as_mut() {
        let index = session
            .controls
            .find("amount")
            .ok_or_else(|| anyhow!("no amount control"))?;
        session.controls.set(index, None, &[0.6]);
    }
    let time = |rig: &Rig<'_>| rig.active.as_ref().map_or(0.0, |s| s.time());
    let before = time(&rig);

    // A save that changes another cue (the LIST pane's edits go the same
    // way, D213).
    show.replace_playlist(edited(0.2, "tint"), &library.library);
    rig.load(&mut show)?;
    rig.frame(&mut show);
    assert_eq!(show.clock().current(), Some(0), "still on the first cue");
    assert!(
        time(&rig) >= before,
        "the live scene's clock runs on through the save: {before} then {}",
        time(&rig)
    );
    let nudged = amount(&rig)?;
    assert!(
        (nudged - 0.6).abs() < 1e-4,
        "the operator's change survives a save that did not touch the live cue: {nudged}"
    );

    // A save that changes the live cue itself applies it.
    show.replace_playlist(edited(0.9, "tint"), &library.library);
    rig.load(&mut show)?;
    rig.frame(&mut show);
    let edited_amount = amount(&rig)?;
    assert!(
        (edited_amount - 0.9).abs() < 1e-4,
        "an edit to the live cue takes effect: {edited_amount}"
    );
    show.finish();
    Ok(())
}

#[test]
fn a_warm_up_the_show_no_longer_needs_is_parked_at_once() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = TempLibrary::new("stale-warm")?;
    let mut rig = Rig::new(&headless)?;
    let mut playlist = Playlist::new("stale warm");
    let mut section = Section::new("all");
    for scene in ["red", "green", "blue"] {
        section.cues.push(cue_of(scene, 3.0, TransitionSpec::cut()));
    }
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.load(&mut show)?;
    // 1.5 s into a 3-second cue: green is warming for the next one.
    for _ in 0..90 {
        rig.frame(&mut show);
    }
    assert_eq!(show.warming_cue(), Some(1), "green warms for cue 2");
    assert_eq!(show.parked_count(), 1, "blue is parked; red is live");

    // +30 s: the next cue is half a minute away again.
    show.command(Command::Extend(30.0));
    rig.frame(&mut show);
    assert_eq!(
        show.parked_count(),
        2,
        "green went back to the cache instead of rendering for 30 s"
    );
    for _ in 0..(30 * 60) {
        rig.frame(&mut show);
    }
    assert_eq!(
        show.warming_cue(),
        Some(1),
        "and warms again before the end"
    );

    // A jump to the last cue in the last seconds of this one.
    show.command(Command::JumpTo(2));
    for _ in 0..3 {
        rig.frame(&mut show);
    }
    assert_eq!(show.clock().current(), Some(2), "blue is live");
    assert_eq!(
        show.parked_count(),
        2,
        "red and green are parked; nothing renders beside blue"
    );
    show.finish();
    Ok(())
}

#[test]
fn a_held_cue_stays_held_through_an_edit_to_the_playlist() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = library_of(
        "edit-held",
        &[("red", "{}", RED_SHADER), ("green", "{}", GREEN_SHADER)],
    )?;
    let mut rig = Rig::new(&headless)?;
    let mut playlist = Playlist::new("edit held");
    let mut section = Section::new("all");
    section.cues.push(cue_of("red", 2.0, TransitionSpec::cut()));
    section
        .cues
        .push(cue_of("green", 2.0, TransitionSpec::cut()));
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.load(&mut show)?;
    for _ in 0..60 {
        rig.frame(&mut show);
    }
    // The operator holds the first scene, then lengthens the next cue.
    show.command(Command::Hold);
    let at = strobe_app::show::edit::At { section: 0, cue: 1 };
    let longer = strobe_app::show::edit::CueEdit::SetDuration(Some(DurationSpec::Seconds(60.0)));
    let (edited, _) = strobe_app::show::edit::apply(show.playlist(), at, &longer)
        .map_err(|why| anyhow!("the edit was refused: {why}"))?;
    show.replace_playlist(edited, &library.library);
    rig.load(&mut show)?;
    // Three seconds: past what was left of the 2-second cue.
    for _ in 0..180 {
        rig.frame(&mut show);
    }
    assert!(show.clock().is_held(), "the hold survived the edit");
    assert_eq!(
        show.clock().current(),
        Some(0),
        "and the held cue is still on"
    );
    show.finish();
    Ok(())
}

#[test]
fn deleting_a_cue_above_the_live_one_keeps_the_show_on_the_live_cue() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = library_of(
        "edit-above",
        &[
            ("red", "{}", RED_SHADER),
            ("green", "{}", GREEN_SHADER),
            ("tint", AMOUNT_JSON, AMOUNT_SHADER),
        ],
    )?;
    let mut rig = Rig::new(&headless)?;
    let mut playlist = Playlist::new("edit above");
    let mut section = Section::new("all");
    for scene in ["red", "green", "tint"] {
        section
            .cues
            .push(cue_of(scene, 30.0, TransitionSpec::cut()));
    }
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.load(&mut show)?;
    rig.frame(&mut show);
    show.command(Command::JumpTo(1));
    for _ in 0..120 {
        rig.frame(&mut show);
    }
    let played = show.clock().elapsed();
    let time = |rig: &Rig<'_>| rig.active.as_ref().map_or(0.0, |s| s.time());
    let before = time(&rig);

    // In the LIST pane, the operator deletes the cue that already played.
    let at = strobe_app::show::edit::At { section: 0, cue: 0 };
    let (edited, _) = strobe_app::show::edit::apply(
        show.playlist(),
        at,
        &strobe_app::show::edit::CueEdit::Delete,
    )
    .map_err(|why| anyhow!("the delete was refused: {why}"))?;
    show.replace_playlist(edited, &library.library);
    rig.load(&mut show)?;
    rig.frame(&mut show);

    let current = show
        .clock()
        .current()
        .ok_or_else(|| anyhow!("nothing is playing after the edit"))?;
    assert_eq!(
        show.cue_scene(current),
        Some("green"),
        "still on the green cue, now the first"
    );
    assert!(
        show.clock().elapsed() >= played,
        "at the same offset: {played} then {}",
        show.clock().elapsed()
    );
    let centre = live_centre(&rig)?;
    assert!(
        centre[1] > 250 && centre[0] == 0,
        "the picture is still green: {centre:?}"
    );
    assert!(
        time(&rig) >= before,
        "the live scene carried on rather than restarting: {before} then {}",
        time(&rig)
    );
    show.finish();
    Ok(())
}

#[test]
fn a_show_that_ends_a_second_time_clears_its_resume_point_again() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = library_of("ends-twice", &[("red", "{}", RED_SHADER)])?;
    let file = library.root.join("resume.toml");
    let mut rig = Rig::new(&headless)?;
    let mut playlist = Playlist::new("twice");
    let mut section = Section::new("all");
    section.cues.push(cue_of("red", 3.0, TransitionSpec::cut()));
    section.cues.push(cue_of("red", 3.0, TransitionSpec::cut()));
    playlist.sections.push(section);
    let writer = strobe_app::show::resume::ResumeWriter::start(file.clone());
    let mut show = Show::new(None, playlist, &library.library, None, Some(writer));
    rig.load(&mut show)?;
    for _ in 0..(7 * 60) {
        rig.frame(&mut show);
    }
    assert!(show.ended(), "the playlist ended");
    // The operator brings it back and lets it run out again; on the way the
    // position is saved (every five seconds).
    show.command(Command::JumpTo(0));
    for _ in 0..(7 * 60) {
        rig.frame(&mut show);
    }
    assert!(show.ended(), "the playlist ended again");
    // The point outlives the end by ten seconds (P-14): a stray Next on the
    // last cue can still be taken back. The writer is a thread, so give it
    // a moment to have written the position saved during the second run.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !file.exists() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        file.exists(),
        "the point is still there right after the end"
    );
    // Frames carry the show's own clock, so ten seconds of them is the
    // grace, with no real waiting.
    for _ in 0..(11 * 60) {
        rig.frame(&mut show);
    }
    show.finish();
    assert!(
        !file.exists(),
        "an ended show leaves no resume point once the grace has run, the second time too"
    );
    Ok(())
}

#[test]
fn editing_a_playlist_that_has_ended_leaves_it_ended_on_its_last_scene() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = library_of(
        "edit-ended",
        &[("red", "{}", RED_SHADER), ("green", "{}", GREEN_SHADER)],
    )?;
    let mut rig = Rig::new(&headless)?;
    let mut playlist = Playlist::new("edit ended");
    let mut section = Section::new("all");
    section.cues.push(cue_of("red", 1.0, TransitionSpec::cut()));
    section
        .cues
        .push(cue_of("green", 1.0, TransitionSpec::cut()));
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.load(&mut show)?;
    for _ in 0..(3 * 60) {
        rig.frame(&mut show);
    }
    assert!(show.ended(), "the playlist played out");
    // "The last scene stays up." The operator, after the show, lengthens
    // the first cue for tomorrow.
    let at = strobe_app::show::edit::At { section: 0, cue: 0 };
    let longer = strobe_app::show::edit::CueEdit::SetDuration(Some(DurationSpec::Seconds(30.0)));
    let (edited, _) = strobe_app::show::edit::apply(show.playlist(), at, &longer)
        .map_err(|why| anyhow!("the edit was refused: {why}"))?;
    show.replace_playlist(edited, &library.library);
    rig.load(&mut show)?;
    for _ in 0..30 {
        rig.frame(&mut show);
    }
    assert!(
        show.ended(),
        "an edit is not a restart: the show is still over, not back on cue {:?}",
        show.clock().current().map(|cue| cue + 1)
    );
    let centre = live_centre(&rig)?;
    assert!(
        centre[1] > 250 && centre[0] == 0,
        "the last scene is still up: {centre:?}"
    );
    // A jump still brings it back.
    show.command(Command::JumpTo(0));
    rig.frame(&mut show);
    assert_eq!(show.clock().current(), Some(0), "jumped back in");
    show.finish();
    Ok(())
}

#[test]
fn a_slow_scene_does_not_stretch_its_cue_past_real_time() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = library_of(
        "slow",
        &[("red", "{}", RED_SHADER), ("green", "{}", GREEN_SHADER)],
    )?;
    let mut rig = Rig::new(&headless)?;
    let mut playlist = Playlist::new("slow");
    let mut section = Section::new("all");
    section.cues.push(cue_of("red", 2.0, TransitionSpec::cut()));
    section
        .cues
        .push(cue_of("green", 2.0, TransitionSpec::cut()));
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.load(&mut show)?;
    // A scene at 2.5 fps: 0.4 s between frames, which the app clamps to
    // 0.1 s for the scene's own clock (`stats::MAX_DT`). The mini PC's
    // 10-volume-clouds played a 2-minute cue for 490 s that way.
    let (scene_dt, wall_dt) = (0.1, 0.4);
    for _ in 0..6 {
        let _ = show.frame(&mut rig.env(), scene_dt, wall_dt);
    }
    assert_eq!(
        show.clock().current(),
        Some(1),
        "2.4 s of real time is past the first cue's 2 s"
    );
    let scene_time = rig.active.as_ref().map_or(0.0, |s| s.time());
    assert!(
        scene_time < 1.0,
        "the scene's own clock still advances by the clamped dt (real time would be 2.4 s): {scene_time}"
    );
    show.finish();
    Ok(())
}

/// A counter in a `$WIDTH`-relative double-buffered pass, so any change of
/// render size changes its size: `resize` restarts it from black and
/// `resize_keeping` carries it over (an exact copy: 32-bit float passes
/// are blitted nearest). Red is the count over [`COUNT_SCALE`].
const RELATIVE_COUNTER_JSON: &str = r#"{ "PASSES": [
    {"TARGET": "count", "DOUBLE_BUFFER": true, "WIDTH": "$WIDTH", "HEIGHT": "$HEIGHT",
     "FLOAT": true, "FULL_PRECISION": true, "FILTER": "nearest"} ] }"#;
const RELATIVE_COUNTER_SHADER: &str = "vec4 renderMain() {\n\
    if (PASSINDEX == 0) { return texture(count, vec2(0.5)) + vec4(1.0, 0.0, 0.0, 0.0); }\n\
    return vec4(texture(count, vec2(0.5)).r / 400.0, 0.0, 0.0, 1.0); }";

/// A full size other than [`SIZE`], as a render-scale step asks for.
const SCALED: [i32; 2] = [40, 22];

#[test]
fn a_scale_change_during_a_warm_up_keeps_what_the_warm_up_drew() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let library = library_of(
            &format!("warm-scale-{api:?}"),
            &[
                ("red", "{}", RED_SHADER),
                ("counter", RELATIVE_COUNTER_JSON, RELATIVE_COUNTER_SHADER),
            ],
        )?;
        let mut rig = Rig::new(&headless)?;
        let mut playlist = Playlist::new("warm scale");
        let mut section = Section::new("all");
        section.cues.push(cue_of("red", 3.0, TransitionSpec::cut()));
        section
            .cues
            .push(cue_of("counter", 3.0, TransitionSpec::cut()));
        playlist.sections.push(section);
        let mut show = Show::new(None, playlist, &library.library, None, None);
        rig.load(&mut show)?;
        // 2 s into the 3-second cue the counter has warmed for about a
        // second. Then the render scale changes: the app's `settle_resize`
        // calls `Show::resize` with the new full size.
        for _ in 0..120 {
            rig.frame(&mut show);
        }
        assert_eq!(show.warming_cue(), Some(1), "{api:?}: the counter warms");
        show.resize(SCALED, 1.0, &mut rig.compositor);
        let mut first_live = None;
        for _ in 0..90 {
            rig.frame(&mut show);
            if first_live.is_none() && show.clock().current() == Some(1) {
                first_live = Some(f32::from(live_centre(&rig)?[0]) / 255.0 * COUNT_SCALE);
            }
        }
        let Some(count) = first_live else {
            return Err(anyhow!("{api:?}: the counter cue never started"));
        };
        // About 120 frames of warm-up (the two seconds before its cue).
        // Wiped at the resize, it would hold only the 60 frames since.
        assert!(
            count > 90.0,
            "{api:?}: the warm-up's history survives a scale change (D153, D440): the \
             counter arrived at {count:.0}"
        );
        show.finish();
    }
    Ok(())
}

#[test]
fn a_scale_change_during_a_crossfade_keeps_the_outgoing_picture() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let library = library_of(
            &format!("fade-scale-{api:?}"),
            &[
                ("counter", RELATIVE_COUNTER_JSON, RELATIVE_COUNTER_SHADER),
                (
                    "black",
                    "{}",
                    "vec4 renderMain() { return vec4(0.0, 0.0, 0.0, 1.0); }",
                ),
            ],
        )?;
        let mut rig = Rig::new(&headless)?;
        let mut playlist = Playlist::new("fade scale");
        let mut section = Section::new("all");
        section
            .cues
            .push(cue_of("counter", 3.0, TransitionSpec::cut()));
        section
            .cues
            .push(cue_of("black", 3.0, TransitionSpec::crossfade(2.0)));
        playlist.sections.push(section);
        let mut show = Show::new(None, playlist, &library.library, None, None);
        rig.load(&mut show)?;
        // Into the crossfade: the mix is the counter's red, fading out.
        let mut frames = 0;
        while !show.composited() && frames < 300 {
            rig.frame(&mut show);
            frames += 1;
        }
        for _ in 0..10 {
            rig.frame(&mut show);
        }
        if !show.composited() {
            return Err(anyhow!("{api:?}: the crossfade never started"));
        }
        let before = rig.centre_of_output(&show)?[0];
        show.resize(SCALED, 1.0, &mut rig.compositor);
        rig.frame(&mut show);
        let after = rig.centre_of_output(&show)?[0];
        // One frame on, the outgoing weight has dropped by 1/120. A wiped
        // counter would count from 1 again: nearly black.
        assert!(
            f32::from(after) > f32::from(before) * 0.8,
            "{api:?}: the outgoing scene keeps its picture through a scale change \
             (D440): red was {before}, then {after}"
        );
        show.finish();
    }
    Ok(())
}

#[test]
fn next_during_a_crossfade_does_not_pop_the_picture() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let library = library_of(
            &format!("fade-next-{api:?}"),
            &[
                ("red", "{}", RED_SHADER),
                ("green", "{}", GREEN_SHADER),
                (
                    "blue",
                    "{}",
                    "vec4 renderMain() { return vec4(0.0, 0.0, 1.0, 1.0); }",
                ),
            ],
        )?;
        let mut rig = Rig::new(&headless)?;
        let mut playlist = Playlist::new("fade next");
        let mut section = Section::new("all");
        section.cues.push(cue_of("red", 6.0, TransitionSpec::cut()));
        section
            .cues
            .push(cue_of("green", 6.0, TransitionSpec::crossfade(4.0)));
        section
            .cues
            .push(cue_of("blue", 6.0, TransitionSpec::crossfade(4.0)));
        playlist.sections.push(section);
        let mut show = Show::new(None, playlist, &library.library, None, None);
        rig.load(&mut show)?;
        // Forty per cent through the red to green fade.
        let mut frames = 0;
        loop {
            rig.frame(&mut show);
            frames += 1;
            let at = show.clock().transition().map_or(0.0, |t| t.progress);
            if show.composited() && at >= 0.4 {
                break;
            }
            if frames > 1200 {
                return Err(anyhow!("{api:?}: the crossfade never reached 40%"));
            }
        }
        let before = rig.compositor.read_output();
        show.command(Command::Next);
        rig.frame(&mut show);
        if !show.composited() {
            return Err(anyhow!("{api:?}: no fade is under way after Next"));
        }
        let after = rig.compositor.read_output();
        assert_eq!(before.len(), after.len(), "{api:?}: same frame size");
        // Red, green and blue of every pixel; alpha is not part of the picture.
        let (mut total, mut count) = (0_u64, 0_u64);
        for (index, (x, y)) in before.iter().zip(&after).enumerate() {
            if index % 4 != 3 {
                total += u64::from(x.abs_diff(*y));
                count += 1;
            }
        }
        let mean = total as f64 / count.max(1) as f64;
        // Without the kept mix the frame jumps to the green scene at full
        // strength: about 100 levels of 255. One frame of fade is a few.
        assert!(
            mean < 8.0,
            "{api:?}: Next at 40% of a fade popped the picture by {mean:.1} levels"
        );
        // And the fade carries on to blue from there.
        for _ in 0..(5 * 60) {
            rig.frame(&mut show);
        }
        let end = rig.centre_of_output(&show)?;
        assert!(
            end[2] > 250 && end[0] == 0 && end[1] == 0,
            "{api:?}: the fade ends on the new scene, got {end:?}"
        );
        show.finish();
    }
    Ok(())
}

#[test]
fn a_crossfade_takes_the_output_from_one_cues_palette_to_the_next() -> Result<()> {
    use strobe_scene::palette::{Crossing, Library};
    const WHITE: &str = "vec4 renderMain() { return vec4(1.0); }";
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let library = library_of(
            &format!("fade-palette-{api:?}"),
            &[("one", "{}", WHITE), ("two", "{}", WHITE)],
        )?;
        let palettes = Library::default();
        // White is drawn as a palette's lightest colour.
        let lightest = |name: &str| -> Result<[f32; 3]> {
            let palette = palettes.find(name).context("a built-in palette")?;
            Ok(strobe_scene::palette::Ramp::new(palette.colours())
                .context("it has colours")?
                .at(1.0)
                .map(|c| c * 255.0))
        };
        let (old, new) = (lightest("Ember")?, lightest("Deep water")?);
        let apart = (0..3).map(|c| (old[c] - new[c]).abs()).fold(0.0, f32::max);
        assert!(apart > 60.0, "the two differ: {old:?} and {new:?}");
        let mut playlist = Playlist::new("fade palette");
        let mut section = Section::new("all");
        for (scene, palette, how) in [
            ("one", "Ember", TransitionSpec::cut()),
            ("two", "Deep water", TransitionSpec::crossfade(2.0)),
        ] {
            let mut cue = cue_of(scene, 3.0, how);
            cue.settings.palette = Some(palette.to_string());
            section.cues.push(cue);
        }
        playlist.sections.push(section);
        let mut rig = Rig::new(&headless)?;
        let mut post = strobe_gfx::Post::new(rig.gl, &rig.caps, SIZE)?;
        let mut show = Show::new(None, playlist, &library.library, None, None);
        rig.load(&mut show)?;
        let mut crossing = Crossing::default();
        let mut last: Option<[f32; 3]> = None;
        let (mut mixed, mut largest) = (0, 0.0_f32);
        for _ in 0..(6 * 60 - 30) {
            rig.frame(&mut show);
            let Some(session) = rig.active.as_mut() else {
                continue;
            };
            assert_eq!(session.palette.resolve(&palettes), None, "both are known");
            let values = session.meta_values();
            let drawn = crossing.step(show.crossing(), values.drawn_palette());
            let source = if show.composited() {
                rig.compositor.output_texture()
            } else {
                session.player.output_texture()
            };
            post.apply(source, &values.with_drawn_palette(drawn))?;
            let pixels = post.read_output();
            let px = pixels.get(..3).context("a pixel")?;
            let now = [px[0], px[1], px[2]].map(f32::from);
            if let Some(last) = last {
                let step = (0..3).map(|c| (now[c] - last[c]).abs()).fold(0.0, f32::max);
                largest = largest.max(step);
            }
            last = Some(now);
            mixed += usize::from(show.crossing().is_some());
            if let Some((_, share)) = show.crossing() {
                for c in 0..3 {
                    let want = old[c] + (new[c] - old[c]) * share;
                    assert!(
                        (now[c] - want).abs() < 3.0,
                        "{api:?}: at {share}: {now:?}, channel {c} for {want}"
                    );
                }
            }
        }
        assert!(mixed > 100, "{api:?}: a two-second fade, {mixed} frames");
        assert!(
            largest < 6.0,
            "{api:?}: no frame jumps to the next palette: {largest} levels"
        );
        let end = last.context("frames were drawn")?;
        assert!(
            (0..3).all(|c| (end[c] - new[c]).abs() < 3.0),
            "{api:?}: it ends in the second cue's: {end:?} for {new:?}"
        );
        show.finish();
    }
    Ok(())
}

#[test]
fn an_extended_cue_is_not_ended_by_an_edit_to_the_playlist() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = library_of(
        "edit-extended",
        &[("red", "{}", RED_SHADER), ("green", "{}", GREEN_SHADER)],
    )?;
    let mut rig = Rig::new(&headless)?;
    let mut playlist = Playlist::new("edit extended");
    let mut section = Section::new("all");
    section.cues.push(cue_of("red", 2.0, TransitionSpec::cut()));
    section
        .cues
        .push(cue_of("green", 2.0, TransitionSpec::cut()));
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.load(&mut show)?;
    for _ in 0..30 {
        rig.frame(&mut show);
    }
    // +30 s twice: a minute on a 2-second cue.
    show.command(Command::Extend(30.0));
    show.command(Command::Extend(30.0));
    let at = strobe_app::show::edit::At { section: 0, cue: 1 };
    let longer = strobe_app::show::edit::CueEdit::SetDuration(Some(DurationSpec::Seconds(60.0)));
    let (edited, _) = strobe_app::show::edit::apply(show.playlist(), at, &longer)
        .map_err(|why| anyhow!("the edit was refused: {why}"))?;
    show.replace_playlist(edited, &library.library);
    rig.load(&mut show)?;
    // Five seconds: well past the cue's own 2 s, far short of its 62 s.
    for _ in 0..300 {
        rig.frame(&mut show);
    }
    assert_eq!(
        show.clock().current(),
        Some(0),
        "the extended cue is still on after the edit"
    );
    assert!(
        show.clock().cue_length() > 60.0,
        "and still carries its extension ({} s)",
        show.clock().cue_length()
    );
    show.finish();
    Ok(())
}

#[test]
fn a_show_resumed_from_a_blacked_out_point_reports_blackout_on_its_first_frame() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = library_of(
        "resume-black",
        &[("red", "{}", RED_SHADER), ("green", "{}", GREEN_SHADER)],
    )?;
    let mut rig = Rig::new(&headless)?;
    let mut playlist = Playlist::new("resume black");
    let mut section = Section::new("all");
    section
        .cues
        .push(cue_of("red", 20.0, TransitionSpec::cut()));
    section
        .cues
        .push(cue_of("green", 20.0, TransitionSpec::cut()));
    playlist.sections.push(section);
    let timeline = strobe_playlist::Timeline::from_playlist(
        &playlist,
        &strobe_playlist::TimelineConfig::default(),
    );
    let point = strobe_playlist::ResumePoint {
        identity: timeline.identity(),
        section: 0,
        cue: 1,
        offset: 3.0,
        blackout: true,
        ..strobe_playlist::ResumePoint::default()
    };
    let mut show = Show::new(None, playlist, &library.library, Some(point), None);
    rig.load(&mut show)?;
    let report = show.frame(&mut rig.env(), DT, DT);
    assert_eq!(
        report.blackout,
        Some(true),
        "the first frame says the show is blacked out"
    );
    assert_eq!(show.clock().current(), Some(1), "on the saved cue");
    show.finish();
    Ok(())
}

#[test]
fn a_staged_scene_mixed_over_a_playing_show_leaves_the_show_running() -> Result<()> {
    // The second live slot (U-32, D974): staging a scene and moving the
    // fader renders a second session and mixes it, and the playlist keeps
    // its clock, its cue and its compiled scenes under it.
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = TempLibrary::new("staged")?;
    let mut rig = Rig::new(&headless)?;
    let mut show = Show::new(None, playlist(), &library.library, None, None);
    rig.load(&mut show)?;
    for _ in 0..30 {
        rig.frame(&mut show);
    }
    // The compositor is built when the context opens, before any of this
    // (Stack::open), so its one program is not the deck's compile.
    let mut mix = Compositor::new(rig.gl, &rig.caps, SIZE)?;
    let cue = show.clock().current();
    let after_load = rig.gl.shader_compiles();

    let blue = library
        .library
        .entries
        .iter()
        .find(|entry| entry.name == "blue")
        .ok_or_else(|| anyhow!("the blue scene is in the library"))?;
    let mut staged = Session::load(
        rig.gl,
        &rig.caps,
        &blue.dir,
        &blue.name,
        [16, 9],
        0.0,
        &mut rig.audio,
    )
    .map_err(|error| anyhow!("staging failed: {error}"))?;
    let staged_compiles = rig.gl.shader_compiles();

    // The fader half way: the staged scene at the live size, mixed with
    // what the show has on the output, for a second of frames.
    staged.player.resize(SIZE)?;
    mix.resize(SIZE)?;
    for _ in 0..60 {
        rig.frame(&mut show);
        staged.advance(
            DT,
            &mut rig.audio,
            Mouse::default(),
            [2026.0, 9.0, 10.0, 0.0],
        );
        let live = rig
            .active
            .as_ref()
            .ok_or_else(|| anyhow!("the show has a scene on the output"))?;
        mix.render(
            live.player.output_texture(),
            staged.player.output_texture(),
            strobe_gfx::Blend::Crossfade,
            0.5,
        );
    }
    let pixels = mix.read_output();
    let offset = ((SIZE[1] / 2 * SIZE[0] + SIZE[0] / 2) * 4) as usize;
    let centre = pixels
        .get(offset..offset + 3)
        .ok_or_else(|| anyhow!("readback too short"))?;
    assert!(
        centre[2] > 100 && centre[0] > 100 && centre[1] < 10,
        "the mix holds the show's red and the staged blue, got {centre:?}"
    );
    assert_eq!(
        show.phase(),
        Phase::Ready,
        "the show is still loaded and ready"
    );
    assert!(!show.ended(), "the playlist did not end");
    assert!(
        show.clock().current().is_some_and(|now| Some(now) >= cue),
        "the clock kept going: {cue:?} to {:?}",
        show.clock().current()
    );
    assert_eq!(
        rig.gl.shader_compiles(),
        staged_compiles,
        "mixing compiled nothing (staging itself compiled {})",
        staged_compiles - after_load
    );
    show.finish();
    Ok(())
}

/// The centre pixel of an RGBA8 frame of `size` read back top row first.
fn centre_of(pixels: &[u8], size: [i32; 2]) -> Result<[u8; 3]> {
    let offset = ((size[1] / 2 * size[0] + size[0] / 2) * 4) as usize;
    let px = pixels
        .get(offset..offset + 3)
        .ok_or_else(|| anyhow!("readback too short"))?;
    Ok([px[0], px[1], px[2]])
}

#[test]
fn the_deck_mixes_over_a_show_mid_transition_in_its_own_target_and_holds_at_staged() -> Result<()> {
    // U-33, D975: the show's compositor holds the show's picture (here the
    // red to green crossfade); the deck's mix of that picture and the staged
    // blue is drawn into a second compositor, so the show's own mix is not
    // overwritten and the show keeps running. At 1 the output is the staged
    // scene alone and the show is still loaded, on a cue.
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = TempLibrary::new("deck-over")?;
    let mut rig = Rig::new(&headless)?;
    let mut show = Show::new(None, playlist(), &library.library, None, None);
    rig.load(&mut show)?;
    let mut deck = Compositor::new(rig.gl, &rig.caps, SIZE)?;
    let blue = library
        .library
        .entries
        .iter()
        .find(|entry| entry.name == "blue")
        .ok_or_else(|| anyhow!("the blue scene is in the library"))?;
    let mut staged = Session::load(
        rig.gl,
        &rig.caps,
        &blue.dir,
        &blue.name,
        [16, 9],
        0.0,
        &mut rig.audio,
    )
    .map_err(|error| anyhow!("staging failed: {error}"))?;
    staged.player.resize(SIZE)?;

    // Into the crossfade, past its middle.
    let mut frames = 0;
    while frames < 600 {
        rig.frame(&mut show);
        frames += 1;
        if show.composited() && show.clock().transition().is_some_and(|t| t.progress > 0.4) {
            break;
        }
    }
    assert!(show.composited(), "the show is mid-transition");
    let shows = centre_of(&rig.compositor.read_output(), rig.compositor.size())?;
    assert!(
        shows[0] > 20 && shows[1] > 20 && shows[2] == 0,
        "the show's own mix is red and green, got {shows:?}"
    );

    staged.advance(
        DT,
        &mut rig.audio,
        Mouse::default(),
        [2026.0, 9.0, 10.0, 0.0],
    );
    deck.render(
        rig.compositor.output_texture(),
        staged.player.output_texture(),
        strobe_gfx::Blend::Crossfade,
        0.5,
    );
    let mixed = centre_of(&deck.read_output(), deck.size())?;
    assert!(
        mixed[2] > 100 && mixed[0] > 10 && mixed[1] > 10,
        "half way holds the show's transition and the staged blue, got {mixed:?}"
    );
    assert!(
        mixed[0].abs_diff(shows[0] / 2) < 16 && mixed[1].abs_diff(shows[1] / 2) < 16,
        "the show's share is half of what it showed: {shows:?} then {mixed:?}"
    );
    let after = centre_of(&rig.compositor.read_output(), rig.compositor.size())?;
    assert_eq!(
        after, shows,
        "the deck drew into its own target: the show's mix is as it was"
    );

    // The same over the show's transition in another mode (D1325): blue
    // light on top of the red and green the show is mixing.
    deck.prepare_layers()?;
    deck.render_layer(
        rig.compositor.output_texture(),
        staged.player.output_texture(),
        strobe_gfx::Layer::Add,
        1.0,
        [1.0, 0.0],
    );
    let added = centre_of(&deck.read_output(), deck.size())?;
    assert!(
        added[0].abs_diff(shows[0]) < 3 && added[1].abs_diff(shows[1]) < 3 && added[2] > 250,
        "Add keeps the show's picture and lights it blue: {shows:?} then {added:?}"
    );

    // Held at the staged scene: the output is blue alone, and the show,
    // which kept running underneath, is loaded and on a cue.
    let cue = show.clock().current();
    for _ in 0..30 {
        rig.frame(&mut show);
        staged.advance(
            DT,
            &mut rig.audio,
            Mouse::default(),
            [2026.0, 9.0, 10.0, 0.0],
        );
        let base = if show.composited() {
            rig.compositor.output_texture()
        } else {
            rig.active
                .as_ref()
                .ok_or_else(|| anyhow!("the show has a scene on the output"))?
                .player
                .output_texture()
        };
        deck.render(
            base,
            staged.player.output_texture(),
            strobe_gfx::Blend::Crossfade,
            1.0,
        );
    }
    let held = centre_of(&deck.read_output(), deck.size())?;
    assert!(
        held[2] > 250 && held[0] < 5 && held[1] < 5,
        "at 1 the output is the staged scene alone, got {held:?}"
    );
    assert_eq!(show.phase(), Phase::Ready, "the playlist is still loaded");
    assert!(!show.ended(), "and has not ended");
    assert!(
        show.clock().current().is_some_and(|now| Some(now) >= cue),
        "and kept its cue: {cue:?} then {:?}",
        show.clock().current()
    );
    show.finish();
    Ok(())
}

#[test]
fn engaging_the_deck_over_a_show_compiles_nothing_once_its_mixer_is_built() -> Result<()> {
    // U-33, D975: the deck's mixer is built when a scene is staged over a
    // show (that is its one compile); moving the fader then resizes it and
    // draws into it, which compile nothing.
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = TempLibrary::new("deck-engage")?;
    let mut rig = Rig::new(&headless)?;
    let mut show = Show::new(None, playlist(), &library.library, None, None);
    rig.load(&mut show)?;
    let before = rig.gl.shader_compiles();
    let mut deck = Compositor::new(rig.gl, &rig.caps, [16, 16])?;
    assert!(
        rig.gl.shader_compiles() > before,
        "building the mixer is where the program compiles"
    );
    let blue = library
        .library
        .entries
        .iter()
        .find(|entry| entry.name == "blue")
        .ok_or_else(|| anyhow!("the blue scene is in the library"))?;
    let mut staged = Session::load(
        rig.gl,
        &rig.caps,
        &blue.dir,
        &blue.name,
        [16, 9],
        0.0,
        &mut rig.audio,
    )
    .map_err(|error| anyhow!("staging failed: {error}"))?;
    deck.prepare_layers()?;
    let built = rig.gl.shader_compiles();
    // The fader leaves 0: the staged scene takes the live size, the mixer
    // is resized to it, and frames are mixed, in a different mode each time
    // (D1325).
    staged.player.resize(SIZE)?;
    deck.resize(SIZE)?;
    for frame in 0..30 {
        rig.frame(&mut show);
        staged.advance(
            DT,
            &mut rig.audio,
            Mouse::default(),
            [2026.0, 9.0, 10.0, 0.0],
        );
        if let Some(live) = rig.active.as_ref() {
            let (live, staged) = (live.player.output_texture(), staged.player.output_texture());
            let modes = strobe_app::deck::DeckMode::ALL;
            match modes[frame % modes.len()].layer() {
                None => deck.render(live, staged, strobe_gfx::Blend::Crossfade, 0.5),
                Some(layer) => deck.render_layer(live, staged, layer, 0.5, [1.0, 0.0]),
            }
        }
    }
    deck.resize([16, 16])?;
    assert_eq!(
        rig.gl.shader_compiles(),
        built,
        "engaging, mixing, changing mode and releasing the deck compiled nothing"
    );
    show.finish();
    Ok(())
}

#[test]
fn a_value_set_on_the_staged_scene_is_still_set_when_it_becomes_the_live_one() -> Result<()> {
    // U-34, D976: Take installs the staged `Session` itself, already
    // compiled, so what was set on it while staged is what plays.
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = preset_library("staged-value")?;
    let mut rig = Rig::new(&headless)?;
    let entry = library
        .library
        .entries
        .first()
        .ok_or_else(|| anyhow!("the tint scene is in the library"))?;
    let mut staged = Session::load(
        rig.gl,
        &rig.caps,
        &entry.dir,
        &entry.name,
        SIZE,
        0.0,
        &mut rig.audio,
    )
    .map_err(|error| anyhow!("staging failed: {error}"))?;
    let index = staged
        .controls
        .find("amount")
        .ok_or_else(|| anyhow!("no amount control"))?;
    staged.controls.set(index, None, &[0.8]);
    for _ in 0..30 {
        staged.advance(
            DT,
            &mut rig.audio,
            Mouse::default(),
            [2026.0, 9.0, 10.0, 0.0],
        );
    }
    // The take: the session is moved into the live slot, as `install` does.
    let _ = rig.active.replace(staged);
    assert!(
        (amount(&rig)? - 0.8).abs() < 1e-4,
        "the value set while staged is the live scene's: {}",
        amount(&rig)?
    );
    let live = rig
        .active
        .as_mut()
        .ok_or_else(|| anyhow!("nothing is playing"))?;
    live.advance(
        DT,
        &mut rig.audio,
        Mouse::default(),
        [2026.0, 9.0, 10.0, 0.0],
    );
    let pixels = live.player.read_output();
    let shown = centre_of(&pixels, live.player.render_size())?;
    assert!(
        shown[0] > 180,
        "and it is what the scene draws, got {shown:?}"
    );
    Ok(())
}

/// A one-cue playlist of `scene`, 30 s long so it outlasts the test.
fn single_cue_playlist(name: &str, scene: &str) -> Playlist {
    let mut playlist = Playlist::new(name);
    let mut section = Section::new("all");
    section
        .cues
        .push(cue_of(scene, 30.0, TransitionSpec::cut()));
    playlist.sections.push(section);
    playlist
}

/// Whether `[r, g, b]` is the solid colour `want` (each channel is 0 or 255
/// in these scenes, so a tolerance of 8 only absorbs filtering).
fn is_colour(px: [u8; 3], want: [u8; 3]) -> bool {
    px.iter()
        .zip(want)
        .all(|(got, want)| got.abs_diff(want) <= 8)
}

#[test]
fn a_staged_playlist_compiles_behind_the_old_show_whose_picture_stays_up_until_it_starts()
-> Result<()> {
    // U-17, D968: opening a playlist over a running one keeps the old
    // show's picture presented while the new one compiles (held with
    // `hold_start`), and nothing goes black or stalls at the swap. This is
    // the Show half of `App::commit_incoming`, driven the way the app
    // does: one compile step of the incoming show, then a frame of the old.
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let old_library = library_of(&format!("staged-old-{api:?}"), &[("red", "{}", RED_SHADER)])?;
        let new_library = library_of(
            &format!("staged-new-{api:?}"),
            &[
                ("green", "{}", GREEN_SHADER),
                (
                    "blue",
                    "{}",
                    "vec4 renderMain() { return vec4(0.0, 0.0, 1.0, 1.0); }",
                ),
            ],
        )?;
        let mut rig = Rig::new(&headless)?;
        let mut old = Show::new(
            None,
            single_cue_playlist("old", "red"),
            &old_library.library,
            None,
            None,
        );
        rig.load(&mut old)?;
        for _ in 0..10 {
            rig.frame(&mut old);
        }
        let red = [255, 0, 0];
        let green = [0, 255, 0];
        let picture = rig.centre_of_output(&old)?;
        assert!(
            is_colour(picture, red),
            "{api:?}: the old show is red, got {picture:?}"
        );

        // The incoming show is staged: held, so it compiles but never starts.
        let mut playlist = single_cue_playlist("new", "green");
        let mut extra = Section::new("more");
        extra.cues.push(cue_of("blue", 30.0, TransitionSpec::cut()));
        playlist.sections.push(extra);
        let mut incoming = Show::new(None, playlist, &new_library.library, None, None);
        incoming.hold_start();
        assert!(
            !incoming.compiled(),
            "{api:?}: nothing is compiled before the first step"
        );

        // Compile the incoming show a step at a time, the old show drawing
        // a frame in between, the way the app's control-window loop does.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        let mut steps = 0;
        let mut frames_during = 0;
        while !incoming.compiled() {
            assert!(
                std::time::Instant::now() < deadline,
                "{api:?}: the staged compile did not finish in 120 s"
            );
            match incoming.compile_step(&mut rig.env()) {
                Step::Waiting => std::thread::sleep(std::time::Duration::from_millis(1)),
                Step::Finished(_) => steps += 1,
                Step::Done => {}
            }
            rig.frame(&mut old);
            frames_during += 1;
            let picture = rig.centre_of_output(&old)?;
            assert!(
                is_colour(picture, red),
                "{api:?}: the old show's picture is still presented while the new one \
                 compiles (step {steps}), got {picture:?}"
            );
            assert_eq!(
                incoming.phase(),
                Phase::Compiling,
                "{api:?}: the held show does not start itself"
            );
            assert!(
                old.phase() == Phase::Ready && !old.ended(),
                "{api:?}: the old show keeps playing"
            );
        }
        assert!(
            frames_during >= 1 && steps >= 2,
            "{api:?}: both scenes compiled behind the old show ({steps} steps, {frames_during} frames)"
        );
        // Several more frames with the new show fully compiled and still
        // held: still the old picture.
        for _ in 0..5 {
            let _ = incoming.compile_step(&mut rig.env());
            rig.frame(&mut old);
            let picture = rig.centre_of_output(&old)?;
            assert!(
                is_colour(picture, red),
                "{api:?}: compiled but held, the old picture stays, got {picture:?}"
            );
        }
        assert_eq!(incoming.phase(), Phase::Compiling, "{api:?}: still held");
        let compiles = rig.gl.shader_compiles();

        // The swap: the old show ends, the new one starts at once.
        old.finish();
        incoming.start_now(None, None, &mut rig.env());
        assert_eq!(
            incoming.phase(),
            Phase::Ready,
            "{api:?}: started by start_now"
        );
        // Read a few frames: the picture is never anything but the old red
        // or the new green (no black frame between), and it ends green.
        let mut seen_green = false;
        for frame in 0..10 {
            rig.frame(&mut incoming);
            let picture = rig.centre_of_output(&incoming)?;
            seen_green |= is_colour(picture, green);
            assert!(
                is_colour(picture, green) || is_colour(picture, red),
                "{api:?}: frame {frame} of the swap is neither the old nor the new picture \
                 (a black or stalled frame), got {picture:?}"
            );
        }
        assert!(seen_green, "{api:?}: the new show's picture arrived");
        assert_eq!(
            rig.gl.shader_compiles(),
            compiles,
            "{api:?}: the swap compiled nothing, the work was done behind the old show"
        );
        incoming.finish();
    }
    Ok(())
}

/// The swap's host over two real shows and a real output: a frame is drawn
/// and the middle pixel read after every step of `changeover::commit`, as a
/// frame of the app's loop could land between any two calls.
struct Swap<'r, 'g> {
    rig: &'r mut Rig<'g>,
    old: Option<Show>,
    new: Option<Show>,
    started: bool,
    pictures: Vec<(&'static str, Result<[u8; 3]>)>,
}

impl Swap<'_, '_> {
    fn look(&mut self, step: &'static str) {
        let composited = if self.started {
            if let Some(new) = self.new.as_mut() {
                self.rig.frame(new);
            }
            self.new.as_ref().is_some_and(Show::composited)
        } else {
            if let Some(old) = self.old.as_mut() {
                self.rig.frame(old);
            }
            self.old.as_ref().is_some_and(Show::composited)
        };
        let picture = self.rig.centre_of(composited);
        self.pictures.push((step, picture));
    }
}

impl Host for Swap<'_, '_> {
    fn end_old_show(&mut self) {
        if let Some(mut old) = self.old.take() {
            old.finish();
        }
        self.look("end old show");
    }
    fn resume_point(&self) -> Option<ResumePoint> {
        None
    }
    fn load_resume_controls(&mut self, _resume: &Option<ResumePoint>) {
        self.look("load resume controls");
    }
    fn resume_writer(&self) -> Option<ResumeWriter> {
        None
    }
    fn adopt_playlist_file(&mut self, _path: &std::path::Path) {
        self.look("adopt file");
    }
    fn no_scene(&mut self) {
        self.look("no scene");
    }
    fn install(&mut self, show: Show) {
        self.new = Some(show);
        self.look("install");
    }
    fn reset_show_state(&mut self) {
        self.look("reset show state");
    }
    fn cancel_loading(&mut self) {
        self.look("cancel loading");
    }
    fn start_now(&mut self, resume: Option<ResumePoint>, writer: Option<ResumeWriter>) {
        if let Some(new) = self.new.as_mut() {
            new.start_now(resume, writer, &mut self.rig.env());
        }
        self.started = true;
        self.look("start now");
    }
    fn announce(&mut self, _name: &str) {
        self.look("announce");
    }
}

#[test]
fn a_staged_playlist_is_swapped_in_by_commit_without_a_black_frame() -> Result<()> {
    // U-17: `changeover::commit`, the sequence `App::commit_incoming` runs,
    // over two real shows. The old show's picture is red; a frame is drawn
    // and read after every call; the picture is red until the call that
    // starts the new show and green after it, and never anything else.
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let old_library = library_of(&format!("swap-old-{api:?}"), &[("red", "{}", RED_SHADER)])?;
        let new_library = library_of(
            &format!("swap-new-{api:?}"),
            &[("green", "{}", GREEN_SHADER)],
        )?;
        let mut rig = Rig::new(&headless)?;
        let mut old = Show::new(
            None,
            single_cue_playlist("old", "red"),
            &old_library.library,
            None,
            None,
        );
        rig.load(&mut old)?;
        for _ in 0..10 {
            rig.frame(&mut old);
        }
        let mut incoming = Show::new(
            None,
            single_cue_playlist("new", "green"),
            &new_library.library,
            None,
            None,
        );
        incoming.hold_start();
        rig.load(&mut incoming)?;
        assert!(incoming.compiled(), "{api:?}: the staged show is compiled");
        let compiles = rig.gl.shader_compiles();

        let mut swap = Swap {
            rig: &mut rig,
            old: Some(old),
            new: None,
            started: false,
            pictures: Vec::new(),
        };
        changeover::commit(&mut swap, incoming, std::path::Path::new("new.synplaylist"));
        // Frames of the new show after the swap, as the loop goes on.
        for _ in 0..5 {
            swap.look("a frame after");
        }
        let pictures = std::mem::take(&mut swap.pictures);
        if let Some(mut new) = swap.new.take() {
            new.finish();
        }
        let red = [255, 0, 0];
        let green = [0, 255, 0];
        let mut started = false;
        let mut seen_green = false;
        for (step, picture) in pictures {
            let picture = picture?;
            started |= step == "start now";
            let ok = if started {
                is_colour(picture, green) || is_colour(picture, red)
            } else {
                is_colour(picture, red)
            };
            assert!(
                ok,
                "{api:?}: after {step:?} the output shows {picture:?} (a black or early frame)"
            );
            if started && !seen_green {
                seen_green = is_colour(picture, green);
            }
            if seen_green {
                assert!(
                    is_colour(picture, green),
                    "{api:?}: once the new show shows, it stays: {step:?} gave {picture:?}"
                );
            }
        }
        assert!(seen_green, "{api:?}: the new show's picture arrived");
        assert_eq!(
            rig.gl.shader_compiles(),
            compiles,
            "{api:?}: the swap compiled nothing"
        );
    }
    Ok(())
}

/// `show`'s playlist with a cue of `scene` added at the end, as the LIST pane
/// does it.
fn with_cue(show: &Show, scene: &str) -> Playlist {
    let mut edited = show.playlist().clone();
    if let Some(section) = edited.sections.last_mut() {
        section
            .cues
            .push(cue_of(scene, 30.0, TransitionSpec::cut()));
    }
    edited
}

/// A two-colour library and a show of `scenes`, 30 s each, a few frames in.
fn playing(tag: &str, rig: &mut Rig<'_>, scenes: &[&str]) -> Result<(TempLibrary, Show)> {
    let library = library_of(
        tag,
        &[
            ("red", "{}", RED_SHADER),
            ("green", "{}", GREEN_SHADER),
            ("tint", AMOUNT_JSON, AMOUNT_SHADER),
        ],
    )?;
    let mut playlist = Playlist::new(tag);
    let mut section = Section::new("all");
    for scene in scenes {
        section
            .cues
            .push(cue_of(scene, 30.0, TransitionSpec::cut()));
    }
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.load(&mut show)?;
    for _ in 0..10 {
        rig.frame(&mut show);
    }
    Ok((library, show))
}

#[test]
fn blackout_and_hold_switched_while_an_edit_compiles_stay_as_they_were_left() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    for black in [true, false] {
        let (library, mut show) = playing("edit-black", &mut rig, &["red", "red"])?;
        if !black {
            show.command(Command::ToggleBlackout);
            show.command(Command::Hold);
        }
        rig.frame(&mut show);
        // The edit brings a scene to compile, which takes seconds on a real
        // driver; the operator's hand is on the desk meanwhile.
        let edited = with_cue(&show, "green");
        show.replace_playlist(edited, &library.library);
        assert_eq!(show.phase(), Phase::Compiling, "a scene to compile");
        assert_eq!(
            show.clock().is_blackout(),
            !black,
            "the output is as it was while it compiles"
        );
        show.command(Command::ToggleBlackout);
        show.command(Command::Unhold);
        rig.load(&mut show)?;
        let report = show.frame(&mut rig.env(), DT, DT);
        assert_eq!(
            show.clock().is_blackout(),
            black,
            "blackout is what the operator made it"
        );
        assert_eq!(report.blackout, Some(black), "and the output is told so");
        assert!(!show.clock().is_held(), "the released hold stays released");
        show.finish();
        rig.active = None;
    }
    Ok(())
}

#[test]
fn a_scene_folder_gone_since_the_load_does_not_take_its_scene_off_an_edited_show() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    let (library, mut show) = playing("edit-gone", &mut rig, &["red", "green"])?;
    // The drive the scenes are on is pulled, and the library listed again.
    let empty = Library {
        dir: library.root.clone(),
        folders: Vec::new(),
        entries: Vec::new(),
    };
    let mut edited = show.playlist().clone();
    if let Some(cue) = edited
        .sections
        .first_mut()
        .and_then(|section| section.cues.last_mut())
    {
        cue.settings.duration = Some(DurationSpec::Seconds(45.0));
    }
    show.replace_playlist(edited, &empty);
    rig.load(&mut show)?;
    rig.frame(&mut show);
    assert_eq!(show.clock().current(), Some(0), "the live cue plays on");
    let centre = live_centre(&rig)?;
    assert!(centre[0] > 250, "still red: {centre:?}");
    show.command(Command::Next);
    rig.frame(&mut show);
    assert_eq!(show.clock().current(), Some(1), "and the next one plays");
    let centre = live_centre(&rig)?;
    assert!(centre[1] > 250, "green, from memory: {centre:?}");
    show.finish();
    Ok(())
}

#[test]
fn a_context_lost_after_the_show_ended_does_not_start_it_from_the_top() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    let (library, mut show) = playing("ended-loss", &mut rig, &["red", "green"])?;
    show.command(Command::Next);
    show.command(Command::Next);
    rig.frame(&mut show);
    assert!(show.ended(), "over, green stays up");
    // As the app does it: everything of the old context goes, and the show is
    // made again from what it says about itself.
    let (source, playlist, point) = show.reload_spec();
    show.finish();
    drop(show);
    rig.active = None;
    let mut again = Show::new(source, playlist, &library.library, point, None);
    again.carry_on();
    rig.load(&mut again)?;
    for _ in 0..5 {
        rig.frame(&mut again);
    }
    let centre = live_centre(&rig)?;
    assert!(centre[1] > 250, "green is up again, not red: {centre:?}");
    assert!(again.ended(), "and the show is still over");
    again.finish();
    Ok(())
}

#[test]
fn a_second_context_loss_while_the_show_reloads_keeps_its_place_and_its_blackout() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    let (library, mut show) = playing("second-loss", &mut rig, &["red", "green"])?;
    show.command(Command::Next);
    rig.frame(&mut show);
    let (source, playlist, point) = show.reload_spec();
    show.finish();
    drop(show);
    rig.active = None;
    let mut first = Show::new(source, playlist, &library.library, point, None);
    first.carry_on();
    // Blacked out while it compiles, and the context goes again before it is
    // done.
    first.command(Command::ToggleBlackout);
    let (source, playlist, point) = first.reload_spec();
    drop(first);
    let mut second = Show::new(source, playlist, &library.library, point, None);
    second.carry_on();
    rig.load(&mut second)?;
    let report = second.frame(&mut rig.env(), DT, DT);
    assert_eq!(second.clock().current(), Some(1), "on the cue it was on");
    assert_eq!(report.blackout, Some(true), "and still dark");
    second.finish();
    Ok(())
}

#[test]
fn a_cue_chosen_to_play_next_is_still_next_after_an_edit() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    let (library, mut show) = playing("edit-queue", &mut rig, &["red", "tint", "red", "green"])?;
    assert!(show.command(Command::PlayNext(3)), "green is next");
    // The operator deletes the cue in between.
    let at = strobe_app::show::edit::At { section: 0, cue: 1 };
    let (edited, _) = strobe_app::show::edit::apply(
        show.playlist(),
        at,
        &strobe_app::show::edit::CueEdit::Delete,
    )
    .map_err(|why| anyhow!("the delete was refused: {why}"))?;
    show.replace_playlist(edited, &library.library);
    rig.load(&mut show)?;
    rig.frame(&mut show);
    let next = show.clock().queued_cue();
    assert_eq!(
        next.and_then(|index| show.cue_scene(index)),
        Some("green"),
        "still the chosen cue, where it is now"
    );
    show.finish();
    Ok(())
}

#[test]
fn deleting_a_cue_does_not_draw_another_length_for_the_random_cue_playing() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    let (library, mut show) = playing("edit-random", &mut rig, &["red", "green", "tint"])?;
    let mut random = show.playlist().clone();
    if let Some(section) = random.sections.first_mut() {
        for cue in &mut section.cues {
            cue.settings.duration = Some(DurationSpec::Random {
                min: Box::new(DurationSpec::Seconds(20.0)),
                max: Box::new(DurationSpec::Seconds(400.0)),
            });
        }
    }
    show.replace_playlist(random, &library.library);
    rig.load(&mut show)?;
    show.command(Command::JumpTo(1));
    rig.frame(&mut show);
    let length = show.clock().cue_length();
    let at = strobe_app::show::edit::At { section: 0, cue: 0 };
    let (edited, _) = strobe_app::show::edit::apply(
        show.playlist(),
        at,
        &strobe_app::show::edit::CueEdit::Delete,
    )
    .map_err(|why| anyhow!("the delete was refused: {why}"))?;
    show.replace_playlist(edited, &library.library);
    rig.load(&mut show)?;
    rig.frame(&mut show);
    assert_eq!(show.clock().current(), Some(0), "green, now the first cue");
    assert!(
        (show.clock().cue_length() - length).abs() < 1e-9,
        "as long as it was drawn: {length} then {}",
        show.clock().cue_length()
    );
    // And a second edit carries the length it has, not what its new place
    // would have drawn.
    let again = with_cue(&show, "red");
    show.replace_playlist(again, &library.library);
    rig.load(&mut show)?;
    rig.frame(&mut show);
    assert!(
        (show.clock().cue_length() - length).abs() < 1e-9,
        "nor after another edit: {length} then {}",
        show.clock().cue_length()
    );
    show.finish();
    Ok(())
}

#[test]
fn an_anchored_show_that_slept_is_back_on_schedule_and_another_carries_on() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    // Twenty minutes with the lid closed, seen by the app as one long frame.
    const SLEPT: f32 = 1200.0;
    for (anchored, held) in [(true, false), (true, true), (false, false)] {
        let mut rig = Rig::new(&headless)?;
        let library = TempLibrary::new("slept")?;
        let mut playlist = Playlist::new("tonight");
        if anchored {
            playlist.anchor = strobe_playlist::WallClockAnchor::from_hm(22, 0);
        }
        let mut section = Section::new("all");
        for scene in ["red", "green", "blue"] {
            section
                .cues
                .push(cue_of(scene, 900.0, TransitionSpec::cut()));
        }
        playlist.sections.push(section);
        let mut show = Show::new(None, playlist, &library.library, None, None);
        rig.seconds_of_day = 22.0 * 3600.0;
        rig.load(&mut show)?;
        for _ in 0..30 {
            rig.frame(&mut show);
        }
        if held {
            show.command(Command::Hold);
        }
        rig.seconds_of_day += SLEPT;
        show.note_gap(SLEPT);
        let _ = show.frame(&mut rig.env(), DT, SLEPT);
        let (cue, elapsed) = (show.clock().current(), show.clock().elapsed());
        if anchored && !held {
            assert_eq!(cue, Some(1), "22:20 is the second quarter of an hour");
            assert!((elapsed - 300.0).abs() < 2.0, "five minutes in: {elapsed}");
        } else {
            assert_eq!(cue, Some(0), "anchored {anchored}, held {held}: it stays");
            assert!(elapsed < 3.0, "where it was: {elapsed}");
        }
        show.finish();
    }
    Ok(())
}

/// The clock stood still while an edit's new scene compiled, seconds on a
/// driver that is left to settle, so each edit put an anchored show that much
/// further behind for the night (D1184).
#[test]
fn an_edit_that_takes_seconds_to_compile_does_not_put_the_show_behind() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    for held in [false, true] {
        let mut rig = Rig::new(&headless)?;
        let (library, mut show) = playing("edit-behind", &mut rig, &["red", "red"])?;
        if held {
            show.command(Command::Hold);
        }
        rig.frame(&mut show);
        let before = show.clock().elapsed();
        show.replace_playlist(with_cue(&show, "green"), &library.library);
        // What the app does each frame meanwhile: the scene plays on.
        for _ in 0..40 {
            show.note_gap(0.05);
            let _ = show.frame(&mut rig.env(), DT, 0.05);
        }
        rig.load(&mut show)?;
        rig.frame(&mut show);
        let went = show.clock().elapsed() - before;
        if held {
            assert!(went < 0.2, "a held cue stands: {went}");
        } else {
            assert!((1.9..2.3).contains(&went), "two seconds went by: {went}");
        }
        show.finish();
    }
    Ok(())
}

#[test]
fn a_loop_playing_far_from_its_anchor_plays_on_after_a_sleep() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    let library = TempLibrary::new("slept-loop")?;
    // A loop from 22:00, left running: by 11:00 the next anchor is nearer
    // than the last, and a start at that hour would wait for it (D430).
    let mut playlist = Playlist::new("lobby");
    playlist.anchor = strobe_playlist::WallClockAnchor::from_hm(22, 0);
    playlist.loop_mode = strobe_playlist::LoopMode::Loop;
    let mut section = Section::new("all");
    for scene in ["red", "green"] {
        section
            .cues
            .push(cue_of(scene, 900.0, TransitionSpec::cut()));
    }
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.seconds_of_day = 22.0 * HOUR;
    rig.load(&mut show)?;
    assert_eq!(rig.at(&mut show, 10.0, 22.0), Some(0), "it plays");
    assert_eq!(rig.at(&mut show, 11.0, 11.0), Some(0), "the morning after");
    // The machine sleeps for ten minutes.
    let before = show.clock().elapsed();
    rig.seconds_of_day += 600.0;
    show.note_gap(600.0);
    for _ in 0..120 {
        rig.frame(&mut show);
    }
    assert_eq!(
        show.waiting_for_anchor(),
        None,
        "a show that is playing is not made to wait eleven hours"
    );
    assert!(
        show.clock().elapsed() > before + 1.5,
        "its cue goes on counting: {before} then {}",
        show.clock().elapsed()
    );
    show.finish();
    Ok(())
}

/// An hour on two scenes from 22:00 every day, played once.
fn nightly() -> Playlist {
    let mut playlist = Playlist::new("nightly");
    playlist.anchor = strobe_playlist::WallClockAnchor::from_hm(22, 0);
    let mut section = Section::new("all");
    for scene in ["red", "green"] {
        section
            .cues
            .push(cue_of(scene, 1800.0, TransitionSpec::cut()));
    }
    playlist.sections.push(section);
    playlist
}

const HOUR: f32 = 3600.0;

impl Rig<'_> {
    /// Frames on `day` at `hours` o'clock, and the cue that is on after them.
    fn at(&mut self, show: &mut Show, day: f32, hours: f32) -> Option<usize> {
        self.day = day;
        self.seconds_of_day = hours * HOUR;
        for _ in 0..3 {
            self.frame(show);
        }
        show.clock().current()
    }
}

#[test]
fn an_anchored_show_that_has_ended_starts_again_the_next_day() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    let library = TempLibrary::new("daily")?;
    let mut show = Show::new(None, nightly(), &library.library, None, None);
    rig.seconds_of_day = 22.0 * HOUR;
    rig.load(&mut show)?;
    assert_eq!(rig.at(&mut show, 10.0, 22.0), Some(0), "the first night");
    // Held, then ended by hand five minutes in: its hour is not over, and it
    // is not put back on.
    show.command(Command::Hold);
    show.command(Command::JumpTo(1));
    show.command(Command::Next);
    for (day, hours, why) in [
        (10.0, 22.1, "ended by hand"),
        (10.0, 22.9, "in the hour it had left"),
        (10.0, 21.95, "the clocks went back an hour"),
        (10.0, 22.2, "and 22:00 came a second time"),
        (10.0, 23.5, "that night"),
        (11.0, 0.0, "midnight"),
        (11.0, 21.99, "the next evening"),
    ] {
        assert_eq!(rig.at(&mut show, day, hours), None, "{why}");
        assert!(show.ended(), "{why}: still over");
    }
    assert!(show.is_on(), "and the computer is kept awake for the next");
    assert_eq!(rig.at(&mut show, 11.0, 22.0), Some(0), "the next night");
    assert!(show.clock().elapsed() < 1.0, "from the top");
    assert!(!show.clock().is_held(), "last night's hold is not left on");
    let centre = live_centre(&rig)?;
    assert!(centre[0] > 250, "red is up: {centre:?}");

    // It plays out, and the machine sleeps until the third night's show.
    show.note_gap(1.5 * HOUR);
    assert_eq!(rig.at(&mut show, 11.0, 23.5), None, "over by its schedule");
    show.note_gap(23.25 * HOUR);
    assert_eq!(rig.at(&mut show, 12.0, 22.75), Some(1), "woken in cue 2");
    show.finish();

    // One that loops, or has no anchor, is not on again once it is over.
    let mut once = nightly();
    once.anchor = None;
    let mut show = Show::new(None, once, &library.library, None, None);
    rig.load(&mut show)?;
    rig.at(&mut show, 10.0, 22.0);
    show.command(Command::JumpTo(1));
    show.command(Command::Next);
    assert_eq!(
        rig.at(&mut show, 11.0, 22.0),
        None,
        "no anchor, no next day"
    );
    assert!(!show.is_on(), "and the computer may sleep");
    show.finish();
    Ok(())
}

#[test]
fn a_cue_put_on_by_hand_is_not_cut_away_when_the_anchor_comes() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    let library = TempLibrary::new("daily-hand")?;
    // Started after its hour: it is over for the day.
    let mut show = Show::new(None, nightly(), &library.library, None, None);
    rig.seconds_of_day = 23.5 * HOUR;
    rig.load(&mut show)?;
    assert_eq!(rig.at(&mut show, 10.0, 23.5), None, "finished for today");
    // Someone puts cue 2 on the next evening, and it is still on at 22:00.
    show.command(Command::JumpTo(1));
    assert_eq!(rig.at(&mut show, 11.0, 21.99), Some(1), "by hand");
    assert_eq!(rig.at(&mut show, 11.0, 22.0), Some(1), "left alone");
    show.command(Command::Next);
    assert_eq!(rig.at(&mut show, 11.0, 22.3), None, "ended by hand");
    assert_eq!(rig.at(&mut show, 12.0, 22.0), Some(0), "the night after");
    show.finish();
    Ok(())
}

/// `playlist` with the length of its second cue changed.
fn mended(playlist: &Playlist, seconds: f64) -> Playlist {
    let mut edited = playlist.clone();
    if let Some(cue) = edited.sections[0].cues.get_mut(1) {
        cue.settings.duration = Some(DurationSpec::Seconds(seconds));
    }
    edited
}

#[test]
fn an_edit_after_a_show_was_ended_by_hand_does_not_bring_it_back_that_day() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = TempLibrary::new("daily-edit")?;
    for lost in [false, true] {
        let mut rig = Rig::new(&headless)?;
        let mut show = Show::new(None, nightly(), &library.library, None, None);
        rig.seconds_of_day = 22.0 * HOUR;
        rig.load(&mut show)?;
        rig.at(&mut show, 10.0, 22.0);
        show.command(Command::JumpTo(1));
        show.command(Command::Next);
        if lost {
            // The context went after it ended, and the edit comes later.
            rig.at(&mut show, 10.0, 22.05);
            let run = show.daily_run();
            let (source, playlist, point) = show.reload_spec();
            drop(show);
            rig.active = None;
            show = Show::new(source, playlist, &library.library, point, None);
            show.carry_on();
            show.follow_run(run);
            rig.load(&mut show)?;
            rig.at(&mut show, 10.0, 22.05);
        }
        // Twice: the second edit finds a show the first has left ended.
        for seconds in [1700.0, 1600.0] {
            show.replace_playlist(mended(&nightly(), seconds), &library.library);
            rig.load(&mut show)?;
            assert_eq!(rig.at(&mut show, 10.0, 22.1), None, "lost {lost}: over");
            assert!(show.ended(), "lost {lost}: it stays ended");
        }
        assert_eq!(rig.at(&mut show, 11.0, 22.0), Some(0), "the next night");
        // Asking for another start time is asking for the schedule.
        show.command(Command::JumpTo(1));
        show.command(Command::Next);
        rig.at(&mut show, 11.0, 22.1);
        let mut moved = nightly();
        moved.anchor = strobe_playlist::WallClockAnchor::from_hm(22, 3);
        show.replace_playlist(moved, &library.library);
        rig.load(&mut show)?;
        assert_eq!(rig.at(&mut show, 11.0, 22.1), Some(0), "a new anchor");
        show.finish();
    }
    Ok(())
}

#[test]
fn an_edit_after_an_anchored_show_ended_by_itself_follows_the_schedule() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let library = TempLibrary::new("daily-extend")?;
    let mut rig = Rig::new(&headless)?;
    let mut show = Show::new(None, nightly(), &library.library, None, None);
    rig.seconds_of_day = 22.9 * HOUR;
    rig.load(&mut show)?;
    assert_eq!(rig.at(&mut show, 10.0, 22.9), Some(1), "in cue 2");
    // Shortened to nothing: its timer ends it, before its hour is over.
    show.command(Command::Extend(-1800.0));
    assert_eq!(rig.at(&mut show, 10.0, 22.9), None, "it played out");
    // A longer last cue is wanted on tonight, and the schedule says it is on.
    show.replace_playlist(mended(&nightly(), 3600.0), &library.library);
    rig.load(&mut show)?;
    assert_eq!(rig.at(&mut show, 10.0, 22.9), Some(1), "back in cue 2");
    show.finish();
    Ok(())
}

#[test]
fn an_ended_show_that_lost_its_context_over_a_sleep_takes_the_new_days_run() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    let library = TempLibrary::new("daily-loss")?;
    let mut show = Show::new(None, nightly(), &library.library, None, None);
    rig.seconds_of_day = 22.0 * HOUR;
    rig.load(&mut show)?;
    rig.at(&mut show, 10.0, 22.0);
    show.command(Command::JumpTo(1));
    show.command(Command::Next);
    assert_eq!(rig.at(&mut show, 10.0, 22.5), None, "over");
    let run = show.daily_run();
    let (source, playlist, point) = show.reload_spec();
    drop(show);
    rig.active = None;
    let mut again = Show::new(source, playlist, &library.library, point, None);
    again.carry_on();
    again.follow_run(run);
    rig.day = 11.0;
    rig.seconds_of_day = 22.25 * HOUR;
    rig.load(&mut again)?;
    rig.at(&mut again, 11.0, 22.25);
    assert_eq!(again.clock().current(), Some(0), "today's run is on");
    assert!((again.clock().elapsed() - 900.0).abs() < 2.0, "15 min in");
    again.finish();
    Ok(())
}

#[test]
fn a_context_lost_over_a_sleep_does_not_leave_an_anchored_show_behind() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    let library = TempLibrary::new("slept-loss")?;
    let mut playlist = Playlist::new("tonight");
    playlist.anchor = strobe_playlist::WallClockAnchor::from_hm(22, 0);
    let mut section = Section::new("all");
    for scene in ["red", "green"] {
        section
            .cues
            .push(cue_of(scene, 900.0, TransitionSpec::cut()));
    }
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.seconds_of_day = 22.0 * 3600.0;
    rig.load(&mut show)?;
    rig.frame(&mut show);
    let (source, playlist, point) = show.reload_spec();
    drop(show);
    rig.active = None;
    let mut again = Show::new(source, playlist, &library.library, point, None);
    again.carry_on();
    rig.seconds_of_day += 1200.0;
    // The first frame after the wake comes while it still compiles.
    again.note_gap(1200.0);
    rig.load(&mut again)?;
    rig.frame(&mut again);
    assert_eq!(again.clock().current(), Some(1), "on the scheduled cue");
    again.finish();
    Ok(())
}

#[test]
fn losing_the_last_cues_scene_to_the_gpu_leaves_the_cue_before_it_up() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    const FATAL: &str = "last-cue-fatal-test";
    let mut rig = Rig::new(&headless)?;
    let library = library_of(
        "last-fatal",
        &[
            ("red", "{}", RED_SHADER),
            ("green", "{}", GREEN_SHADER),
            (FATAL, "{}", RED_SHADER),
        ],
    )?;
    let mut playlist = Playlist::new("once");
    let mut section = Section::new("all");
    for scene in ["red", "green", FATAL] {
        section
            .cues
            .push(cue_of(scene, 30.0, TransitionSpec::cut()));
    }
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.load(&mut show)?;
    rig.frame(&mut show);
    show.command(Command::JumpTo(2));
    rig.frame(&mut show);
    // It takes the context down and is set aside.
    let (source, playlist, point) = show.reload_spec();
    drop(show);
    rig.active = None;
    strobe_diag::restart::quarantine_while_playing(FATAL);
    let mut again = Show::new(source, playlist, &library.library, point, None);
    again.carry_on();
    rig.load(&mut again)?;
    for _ in 0..5 {
        rig.frame(&mut again);
    }
    let centre = live_centre(&rig)?;
    assert!(
        centre[1] > 250,
        "green, not the first cue's red: {centre:?}"
    );
    assert!(again.ended(), "and the show is over");
    again.finish();
    Ok(())
}

#[test]
fn a_scene_and_a_transition_mended_since_are_tried_again_on_an_edit() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    let library = TempLibrary::new("mended")?;
    let wipe = library.root.join("wipe.glsl");
    std::fs::write(&wipe, "vec4 transition(vec2 uv) { return nonsense; }")?;
    let mut playlist = Playlist::new("mended");
    let mut section = Section::new("all");
    section
        .cues
        .push(cue_of("red", 30.0, TransitionSpec::cut()));
    section.cues.push(cue_of(
        "broken",
        30.0,
        TransitionSpec {
            kind: strobe_playlist::TransitionKind::Shader(wipe.clone()),
            duration: DurationSpec::Seconds(1.0),
        },
    ));
    playlist.sections.push(section);
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.load(&mut show)?;
    rig.frame(&mut show);
    assert!(show.cue_failure(1).is_some(), "broken");
    let before = rig.compositor.custom_count();

    // An edit with nothing mended compiles neither again.
    let compiles = rig.gl.shader_compiles();
    let edited = with_cue(&show, "red");
    show.replace_playlist(edited, &library.library);
    rig.load(&mut show)?;
    assert_eq!(
        rig.gl.shader_compiles(),
        compiles,
        "nothing changed on disk"
    );

    let main = library.root.join("broken.synScene").join("main.glsl");
    std::fs::write(&main, format!("{GREEN_SHADER}\n// mended"))?;
    std::fs::write(
        &wipe,
        "vec4 transition(vec2 uv) { return mix(getFromColor(uv), getToColor(uv), progress); }",
    )?;
    let edited = with_cue(&show, "red");
    show.replace_playlist(edited, &library.library);
    rig.load(&mut show)?;
    assert_eq!(show.cue_failure(1), None, "the mended scene plays");
    assert_eq!(
        rig.compositor.custom_count(),
        before + 1,
        "and so does the mended transition"
    );
    show.command(Command::Next);
    rig.frame(&mut show);
    assert_eq!(show.clock().current(), Some(1), "its cue is not skipped");
    show.finish();
    Ok(())
}

#[test]
fn compiles_between_two_frames_are_not_blamed_on_the_playing_scenes_script() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    let (library, mut show) = playing("behind", &mut rig, &["red"])?;
    let mut behind = Show::new(
        None,
        single_cue_playlist("next", "green"),
        &library.library,
        None,
        None,
    );
    behind.hold_start();
    rig.load(&mut behind)?;
    rig.frame(&mut show);
    assert_eq!(show.runtime_compiles(), 0, "those were the staged show's");
    show.finish();
    Ok(())
}

#[test]
fn a_scene_read_for_another_backend_still_loads() -> Result<()> {
    // A fail-over to ANGLE while a worker read the scene (D1165).
    use strobe_app::session::{Prepare, SceneRead};
    for (read_for, api) in [
        (Api::DesktopCore33, Api::Gles30),
        (Api::Gles30, Api::DesktopCore33),
    ] {
        let Some(dialect) =
            context(read_for)?.map(|other| Caps::from_info(other.gl().info()).dialect)
        else {
            continue;
        };
        let Some(headless) = context(api)? else {
            continue;
        };
        let library = TempLibrary::new(&format!("failover-{api:?}"))?;
        let dir = library.root.join("green.synScene");
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let read = SceneRead::read(
            &dir,
            true,
            Some(Prepare {
                dialect,
                cache: None,
            }),
        )?;
        let mut audio = AudioInput::new(false);
        let loaded = Session::begin_read(gl, &caps, read, &dir, "green", SIZE, 0.0, &mut audio)
            .and_then(|pending| pending.finish(gl, &caps));
        assert!(
            loaded.is_ok(),
            "read for {read_for:?}, built on {api:?}: {:?}",
            loaded.err().map(|e| e.to_string())
        );
    }
    Ok(())
}

/// A busy computer or a network drive: each read of a scene's folder used to
/// hold the picture for as long as it took (T480 at 48% CPU, 51 to 70 ms; D1211).
#[test]
fn a_playlist_opened_behind_a_picture_never_waits_for_a_slow_disk() -> Result<()> {
    use std::time::{Duration, Instant};
    const SLOW: Duration = Duration::from_millis(400);
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let mut rig = Rig::new(&headless)?;
    if !rig.gl.links_off_thread() {
        strobe_gfx::skip::note(format_args!("this context links on the calling thread"));
        return Ok(());
    }
    let library = TempLibrary::new("slow-disk-show")?;
    std::fs::write(
        library.root.join("wipe.glsl"),
        "vec4 transition(vec2 uv) { return mix(getFromColor(uv), getToColor(uv), progress); }",
    )?;
    let mut playlist = Playlist::new("slow");
    let mut section = Section::new("all");
    for scene in ["red", "broken", "green"] {
        let mut transition = TransitionSpec::crossfade(1.0);
        transition.kind = strobe_playlist::TransitionKind::Shader("wipe.glsl".into());
        section.cues.push(cue_of(scene, 30.0, transition));
    }
    playlist.sections.push(section);
    let file = library.root.join("slow.toml");
    let mut show = Show::new(Some(file), playlist, &library.library, None, None);
    strobe_app::prerender::make_disk_slow(SLOW, "slow-disk-show");
    rig.gl.picture_is_live(true);
    let (began, mut worst) = (Instant::now(), Duration::ZERO);
    loop {
        let step = Instant::now();
        let came = show.compile_step(&mut rig.env());
        worst = worst.max(step.elapsed());
        if came == Step::Done {
            break;
        }
        assert!(began.elapsed() < Duration::from_secs(60), "it never ends");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(began.elapsed() >= SLOW, "the disk was slow");
    assert!(worst < SLOW / 2, "one step held the picture for {worst:?}");
    assert_eq!(show.phase(), Phase::Ready, "and it starts");
    assert!(
        show.cue_failure(1).is_some(),
        "a broken scene is still found"
    );
    assert!(
        show.cue_failure(2).is_none(),
        "and a good one after it plays"
    );
    show.finish();
    Ok(())
}

#[test]
fn a_scene_asked_for_is_read_on_a_worker_and_an_edit_meanwhile_is_seen() -> Result<()> {
    use std::time::{Duration, Instant};
    use strobe_app::arriving::{Arrival, Arriving};
    const SLOW: Duration = Duration::from_millis(300);
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    if !gl.links_off_thread() {
        strobe_gfx::skip::note(format_args!("this context links on the calling thread"));
        return Ok(());
    }
    let caps = Caps::from_info(gl.info());
    let library = TempLibrary::new("slow-disk-load")?;
    let dir = library.root.join("green.synScene");
    let mut audio = AudioInput::new(false);
    let parked = strobe_app::prerender::stamp(&dir);
    strobe_app::prerender::make_disk_slow(SLOW, "slow-disk-load");
    let ask = |parked| Arriving::ask(gl, &caps, &dir, "green", SIZE, 0.0, parked);
    let mut until = |scene: &mut Arriving, wanted: Arrival| -> Result<Duration> {
        let (began, mut worst) = (Instant::now(), Duration::ZERO);
        loop {
            let step = Instant::now();
            let found = scene.poll(gl, &caps, &mut audio, strobe_gfx::Settle::Asked)?;
            worst = worst.max(step.elapsed());
            if found == wanted {
                return Ok(worst);
            }
            anyhow::ensure!(
                began.elapsed() < Duration::from_secs(60),
                "never {wanted:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    gl.picture_is_live(true);
    let began = Instant::now();
    let mut scene = ask(None);
    assert!(began.elapsed() < SLOW / 2, "asking reads nothing");
    let worst = until(&mut scene, Arrival::Ready)?;
    assert!(worst < SLOW / 2, "a poll held the picture for {worst:?}");

    // Asked for again: the same request, until the scene is edited.
    let settled = |scene: &mut Arriving| {
        std::thread::sleep(SLOW * 2);
        scene.is_outdated()
    };
    scene.ask_again();
    assert!(!scene.is_outdated(), "still being looked at");
    assert!(!settled(&mut scene), "nothing changed");
    std::fs::write(
        dir.join("main.glsl"),
        "vec4 renderMain() { return vec4(0.5); }",
    )?;
    scene.ask_again();
    assert!(settled(&mut scene), "an edit has to be read");
    let pending = scene.into_pending().ok_or_else(|| anyhow!("not built"))?;
    pending.finish(gl, &caps)?;

    // The copy that is parked is from before the edit: the scene is read. With
    // the folder as it was, nothing is.
    let mut scene = ask(parked);
    until(&mut scene, Arrival::Ready)?;
    let mut scene = ask(scene.stamp());
    until(&mut scene, Arrival::Parked)?;
    assert!(scene.into_pending().is_none(), "nothing was built");

    // With no picture there is nothing to hold up.
    gl.picture_is_live(false);
    let mut scene = ask(None);
    scene.poll(gl, &caps, &mut audio, strobe_gfx::Settle::Asked)?;
    assert!(scene.pending().is_some(), "read by the first poll");
    // A folder that is gone is an error and not a wait.
    let missing = library.root.join("gone.synScene");
    let mut gone = Arriving::ask(gl, &caps, &missing, "gone", SIZE, 0.0, None);
    assert!(
        gone.poll(gl, &caps, &mut audio, strobe_gfx::Settle::Asked)
            .is_err(),
        "it does not load"
    );
    Ok(())
}

/// Two scenes that show their one control, in red and in blue, each with a
/// `moving` preset in which an LFO moves it twice a second (D1222).
fn reacting_library(tag: &str) -> Result<TempLibrary> {
    let library = library_of(
        tag,
        &[
            ("red", AMOUNT_JSON, AMOUNT_SHADER),
            (
                "blue",
                AMOUNT_JSON,
                "vec4 renderMain() { return vec4(0.0, 0.0, amount, 1.0); }",
            ),
        ],
    )?;
    for name in ["red", "blue"] {
        let presets = library.root.join(format!("{name}.synScene/presets"));
        std::fs::create_dir_all(&presets)?;
        std::fs::write(
            presets.join("moving.json"),
            r#"{ "name": "moving", "scene": { "amount": 0.25 },
                 "reactions": { "amount": { "on": "lfo", "shape": "sine",
                     "rate": { "hz": 2.0 }, "attack": 0.0, "release": 0.0,
                     "amount": 0.75 } } }"#,
        )?;
    }
    Ok(library)
}

#[test]
fn both_scenes_of_a_crossfade_react_and_a_plain_cue_after_them_is_still() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let library = reacting_library(&format!("react-{api:?}"))?;
        let mut rig = Rig::new(&headless)?;
        let mut playlist = Playlist::new("react");
        let mut section = Section::new("all");
        for (scene, preset, transition) in [
            ("red", Some("moving"), TransitionSpec::cut()),
            ("blue", Some("moving"), TransitionSpec::crossfade(2.0)),
            ("red", None, TransitionSpec::cut()),
        ] {
            let mut cue = cue_of(scene, 3.0, transition);
            cue.preset = preset.map(str::to_string);
            section.cues.push(cue);
        }
        playlist.sections.push(section);
        let mut show = Show::new(None, playlist, &library.library, None, None);
        rig.load(&mut show)?;
        let compiles = rig.gl.shader_compiles();
        // The middle second of the crossfade: each scene's channel goes up
        // and down, which its fading weight alone cannot do.
        let (mut red, mut blue) = (Vec::new(), Vec::new());
        let mut mixed = 0;
        for _ in 0..(9 * 60) {
            rig.frame(&mut show);
            match show.clock().current() {
                Some(1) if show.composited() => {
                    mixed += 1;
                    if (20..100).contains(&mixed) {
                        let [r, _, b] = rig.centre_of_output(&show)?;
                        red.push(r);
                        blue.push(b);
                    }
                }
                Some(2) => break,
                _ => {}
            }
            if show.clock().current() == Some(0) {
                assert!(
                    (amount(&rig)? - 0.25).abs() < 1e-5,
                    "{api:?}: the operator's value never moves"
                );
            }
        }
        let turns = |line: &[u8]| {
            let rises = line.windows(6).any(|w| w[5] > w[0].saturating_add(3));
            let falls = line.windows(6).any(|w| w[0] > w[5].saturating_add(3));
            rises && falls
        };
        assert!(turns(&red), "{api:?}: the outgoing scene reacts: {red:?}");
        assert!(turns(&blue), "{api:?}: the incoming scene reacts: {blue:?}");
        // The red scene again, with no preset: at its default and still.
        for _ in 0..30 {
            rig.frame(&mut show);
            assert_eq!(
                live_centre(&rig)?,
                [0, 0, 0],
                "{api:?}: the last cue's reaction is not carried in"
            );
        }
        assert_eq!(
            rig.gl.shader_compiles(),
            compiles,
            "{api:?}: reacting compiles nothing"
        );
        show.finish();
    }
    Ok(())
}

/// Moves the live scene's `amount`, as the operator's slider does.
fn slide(rig: &mut Rig<'_>, value: f32) -> Result<()> {
    let session = rig
        .active
        .as_mut()
        .ok_or_else(|| anyhow!("nothing is playing"))?;
    let index = session
        .controls
        .find("amount")
        .ok_or_else(|| anyhow!("no amount control"))?;
    session.controls.set(index, None, &[value]);
    Ok(())
}

/// Moves one of the output's controls.
fn slide_output(rig: &mut Rig<'_>, name: &str, value: f32) -> Result<()> {
    let session = rig
        .active
        .as_mut()
        .ok_or_else(|| anyhow!("nothing is playing"))?;
    let index = session
        .meta
        .find(name)
        .ok_or_else(|| anyhow!("no meta `{name}`"))?;
    session.meta.set(index, None, &[value]);
    Ok(())
}

/// Two scenes with an `amount`, a cue of each: four bars, then ten seconds
/// after a one-second crossfade.
fn recordable(tag: &str) -> Result<(TempLibrary, Playlist)> {
    let library = reacting_library(tag)?;
    let mut playlist = Playlist::new("moves");
    playlist.loop_mode = strobe_playlist::LoopMode::Loop;
    let mut section = Section::new("all");
    let mut first = cue_of("red", 8.0, TransitionSpec::cut());
    first.settings.duration = Some(DurationSpec::Bars(4));
    section.cues.push(first);
    section
        .cues
        .push(cue_of("blue", 10.0, TransitionSpec::crossfade(1.0)));
    playlist.sections.push(section);
    Ok((library, playlist))
}

#[test]
fn moves_recorded_into_a_cue_are_saved_with_it_and_replayed_in_time() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let (library, playlist) = recordable(&format!("moves-{api:?}"))?;
        let mut rig = Rig::new(&headless)?;
        let mut show = Show::new(None, playlist, &library.library, None, None);
        assert!(!show.start_recording(), "{api:?}: no cue plays yet");
        rig.load(&mut show)?;
        let compiles = rig.gl.shader_compiles();
        for _ in 0..60 {
            rig.frame(&mut show);
        }
        assert!(show.start_recording(), "{api:?}: armed on the first cue");
        // Up over two seconds, and the brightness down at once.
        slide_output(&mut rig, "brightness", 0.125)?;
        for step in 1..=120 {
            slide(&mut rig, step as f32 / 120.0)?;
            rig.frame(&mut show);
        }
        // The cue ends by itself, and the recording with it.
        let mut recorded = false;
        for _ in 0..(8 * 60) {
            recorded |= show.frame(&mut rig.env(), DT, DT).recorded;
            if show.clock().current() == Some(1) {
                break;
            }
        }
        assert!(recorded, "{api:?}: the app hears of an edit to save");
        assert!(!show.moves().is_recording(), "{api:?}: over with the cue");
        let text = strobe_playlist::write::to_toml(show.playlist());
        let saved = strobe_playlist::parse::parse(&text).map_err(|e| anyhow!("{e}\n{text}"))?;
        assert_eq!(&saved, show.playlist(), "{api:?}: it round trips: {text}");
        let moves = saved.sections[0].cues[0]
            .moves
            .clone()
            .ok_or_else(|| anyhow!("{api:?}: nothing in the cue: {text}"))?;
        assert_eq!(
            moves.base,
            strobe_playlist::TimeBase::Beats,
            "{api:?}: a cue in bars, with a steady tempo"
        );
        let points = moves.controls.get("amount").map_or(0, |l| l.points.len());
        assert!(
            (2..=6).contains(&points),
            "{api:?}: a sweep is a few points: {text}"
        );

        // The operator turned the brightness down, so it is down on this cue
        // as well, until they turn it up.
        let carried = meta(&rig, "brightness")?;
        assert!((carried - 0.125).abs() < 1e-3, "{api:?}: {carried}");
        slide_output(&mut rig, "brightness", 0.5)?;
        rig.frame(&mut show);

        // The first cue again: its lanes play with nobody at the sliders.
        show.command(Command::JumpTo(0));
        rig.frame(&mut show);
        assert!(amount(&rig)? < 0.01, "{api:?}: from the cue's own value");
        for _ in 0..120 {
            rig.frame(&mut show);
        }
        let half = amount(&rig)?;
        assert!((half - 0.5).abs() < 0.05, "{api:?}: half way: {half}");
        let red = live_centre(&rig)?[0];
        assert!((115..=140).contains(&red), "{api:?}: on the picture: {red}");
        let dark = meta(&rig, "brightness")?;
        assert!((dark - 0.125).abs() < 1e-3, "{api:?}: the output's: {dark}");

        // Hold stops it, and it goes on from there.
        show.command(Command::Hold);
        for _ in 0..60 {
            rig.frame(&mut show);
        }
        let held = amount(&rig)?;
        assert!((held - half).abs() < 0.02, "{api:?}: held: {half} {held}");
        show.command(Command::Unhold);
        for _ in 0..90 {
            rig.frame(&mut show);
        }
        assert!(amount(&rig)? > 0.95, "{api:?}: to the top");

        // The next cue fades in with its own controls and the brightness the
        // operator had, not the last cue's.
        show.command(Command::Next);
        rig.frame(&mut show);
        assert_eq!(show.clock().current(), Some(1), "{api:?}: the next cue");
        assert!(amount(&rig)? < 0.01, "{api:?}: its own amount");
        let brightness = meta(&rig, "brightness")?;
        assert!(
            (brightness - 0.5).abs() < 1e-3,
            "{api:?}: the recorded brightness stays with its cue: {brightness}"
        );
        assert_eq!(
            rig.gl.shader_compiles(),
            compiles,
            "{api:?}: recording and replaying compile nothing"
        );
        show.finish();
    }
    Ok(())
}

#[test]
fn an_edit_while_recording_keeps_the_recording_and_the_live_scene() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let (library, playlist) = recordable("moves-edit")?;
    let mut rig = Rig::new(&headless)?;
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.load(&mut show)?;
    for _ in 0..60 {
        rig.frame(&mut show);
    }
    show.start_recording();
    slide(&mut rig, 0.75)?;
    rig.frame(&mut show);
    let beats = show.clock().beats();
    // Another cue is put in front of the live one.
    let mut edited = show.playlist().clone();
    edited.sections[0]
        .cues
        .insert(0, cue_of("blue", 5.0, TransitionSpec::cut()));
    show.replace_playlist(edited, &library.library);
    rig.load(&mut show)?;
    rig.frame(&mut show);
    assert_eq!(show.clock().current(), Some(1), "still on the same cue");
    let went_on = show.clock().beats() - beats;
    assert!((0.0..0.2).contains(&went_on), "its beats too: {went_on}");
    assert!(show.take_recorded() || !show.moves().is_recording(), "kept");
    let cues = &show.playlist().sections[0].cues;
    assert!(cues[0].moves.is_none(), "not in the cue now first");
    let lanes = cues[1].moves.as_ref().map(strobe_playlist::CueMoves::lanes);
    assert_eq!(lanes, Some(1), "in the one it was made on");
    for _ in 0..30 {
        rig.frame(&mut show);
    }
    let now = amount(&rig)?;
    assert!(
        (now - 0.75).abs() < 1e-4,
        "where the operator left it: {now}"
    );
    show.finish();
    Ok(())
}

#[test]
fn a_show_resumed_mid_cue_takes_its_recorded_moves_up_where_they_were() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let (library, mut playlist) = recordable("moves-resume")?;
    let text = "[[sections]]\nname = \"s\"\ncues = [{ scene = \"red\", moves = { \
                length = 8, controls = { amount = [[0, 0], [8, 1]] }, \
                output = { brightness = [[0, 0], [8, 1]] } } }]";
    let written = strobe_playlist::parse::parse(text).map_err(|e| anyhow!("{e}"))?;
    playlist.sections[0].cues[0]
        .moves
        .clone_from(&written.sections[0].cues[0].moves);
    let mut rig = Rig::new(&headless)?;
    let mut show = Show::new(None, playlist, &library.library, None, None);
    rig.load(&mut show)?;
    for _ in 0..180 {
        rig.frame(&mut show);
    }
    slide_output(&mut rig, "brightness", 0.875)?;
    rig.frame(&mut show);
    let targets = rig
        .active
        .as_ref()
        .map(|session| show.operators_targets(session))
        .ok_or_else(|| anyhow!("nothing is playing"))?;
    let (source, playlist, point) = show.reload_spec();
    show.finish();
    drop(show);
    rig.active = None;

    let mut again = Show::new(source, playlist, &library.library, point, None);
    again.carry_on();
    rig.load(&mut again)?;
    rig.frame(&mut again);
    let first = amount(&rig)?;
    assert!(
        (first - 0.377).abs() < 0.02,
        "three seconds into the sweep on the first frame: {first}"
    );
    // As the app does it once the cue is up.
    let session = rig
        .active
        .as_mut()
        .ok_or_else(|| anyhow!("nothing is playing"))?;
    session.restore_control_targets(&targets);
    again.targets_restored(session, &targets);
    for _ in 0..60 {
        rig.frame(&mut again);
    }
    let on = amount(&rig)?;
    assert!((on - 0.5).abs() < 0.03, "the sweep goes on: {on}");
    let brightness = meta(&rig, "brightness")?;
    assert!(
        (brightness - 0.875).abs() < 1e-4,
        "what the operator took stays taken: {brightness}"
    );
    again.finish();
    Ok(())
}

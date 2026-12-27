// ============================================================================
// Module:       engine (integration test)
// Description:  Runs the whole engine on headless GL in both dialects: every
//               Shadertoy fixture through convert then autocontrol, and every
//               library scene with its CONTROLS stripped.
//
// Dependencies: anyhow; strobe-autocontrol, strobe-shadertoy, strobe-gfx, strobe-scene
// ============================================================================

//! End-to-end tests for the auto-generated controls engine.
//!
//! Each test opens a headless EGL context (Mesa llvmpipe on a CI runner).
//! Without one the tests report a skip and pass, unless
//! `STROBE_REQUIRE_HEADLESS_GL` is set, which CI's Linux job does.
//!
//! What is pinned here:
//!
//! - **Compiles in both dialects.** `generate` compiles the original and the
//!   finished scene in the context's dialect, so success on a desktop 3.3
//!   core context and on a GLES 3.0 context is the proof.
//! - **Something is kept, or the reason is documented.** [`NO_CONTROLS`]
//!   lists the fixtures that have nothing tunable in them and says why.
//! - **Every kept control visibly changes the image**, by its measured score
//!   and again independently on the finished scene.
//! - **The rewrite is faithful**: with every control at its default the
//!   picture is the original's, and no line of any file moved.
//! - **Deterministic**: a second run gives an identical report, the same
//!   controls and the same GLSL.
//! - **A step at a time is the same run** (D558): a [`Job`] stepped to its end
//!   gives what [`generate`] gives, and one dropped at any step leaves no GL
//!   object behind.

use anyhow::{Context as _, Result, anyhow, bail};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use strobe_autocontrol::generate::{
    Choice, GenerateError, Generated, Job, Options, Phase, authored_controls, generate,
    generate_scripted, rewrite_chosen,
};
use strobe_autocontrol::output::write_scene;
use strobe_autocontrol::report::Verdict;
use strobe_autocontrol::score::{Rig, ScoreOptions, ScriptFactory, ScriptFeed, difference};
use strobe_autocontrol::source::Sources;
use strobe_gfx::{Api, Caps, Headless};
use strobe_scene::SceneFolder;
use strobe_scene::control::ControlKind;
use strobe_scene::names::{is_glsl_identifier, is_reserved};
use strobe_shadertoy::{Shader, convert};

const BOTH: [Api; 2] = [Api::DesktopCore33, Api::Gles30];

/// Fixtures (of the converter's nine) with nothing tunable in them, and why.
/// The engine is meant to find nothing here: a control for a structural
/// literal is worse than no control.
const NO_CONTROLS: [(&str, &str); 6] = [
    (
        "buffer_feedback",
        "a counter: `prev + vec4(1.0 / 255.0)` is bookkeeping, and there is no colour or scale",
    ),
    (
        "chain_four_buffers",
        "four pass-through buffers; the only literals are `1.0 / 255.0` and masks",
    ),
    (
        "gl_traps",
        "`const int MODE` feeds a `case` label (a uniform cannot), and the vec3s are axis masks",
    ),
    (
        "missing_texture",
        "`0.2 + 0.5 * texture(..)` is a gain on a texture, not a coordinate scale or colour",
    ),
    (
        "music",
        "the literals are texture row coordinates and a texel-width normalisation",
    ),
    (
        "single_image",
        "`iTime + uv.xyx + vec3(0.0, 2.0, 4.0)`: a phase offset (not in 0..1) and no time multiplier",
    ),
];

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

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn scratch(tag: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("autocontrol-{tag}"))
}

/// Every Shadertoy fixture: the converter's, then this crate's.
fn fixtures() -> Result<Vec<(String, PathBuf)>> {
    let mut found = Vec::new();
    for dir in [
        manifest().join("../strobe-shadertoy/tests/fixtures"),
        manifest().join("tests/fixtures"),
    ] {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .with_context(|| dir.display().to_string())?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect();
        files.sort();
        for path in files {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            found.push((stem, path));
        }
    }
    Ok(found)
}

/// Converts a fixture, writes it into a library of this test's own, and
/// loads the folder.
fn import(name: &str, path: &Path) -> Result<SceneFolder> {
    let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    let shader = Shader::from_json(&text)?;
    let converted = convert(&shader, &strobe_shadertoy::Options::default())?;
    // One library per test: tests run in parallel, and two of them writing
    // the same fixture into one folder (`write` replaces it) let one read
    // it half rewritten. That was CI run 255's "st_clock undeclared".
    let test = std::thread::current()
        .name()
        .unwrap_or("test")
        .replace(|c: char| !c.is_ascii_alphanumeric(), "_");
    let library = scratch(&format!("import-{test}-{name}"));
    let dir = strobe_shadertoy::convert::write(&converted, &library, true)?;
    Ok(SceneFolder::load(&dir)?)
}

/// The library scenes: `scenes/` at the workspace root.
fn library_scenes() -> Result<Vec<PathBuf>> {
    Ok(strobe_scene::load::scan(&manifest().join("../../scenes"))?)
}

/// Halves a `FIXED_SIZE` pass until it is no wider than `WIDEST`.
///
/// Such a pass ignores the small frames the engine scores with, so one
/// fluid simulation at its full 1024x576 ran a shard past nextest's five
/// minutes on llvmpipe. The test is about which controls are found, not
/// the picture, so its copy of the scene simulates on a coarser grid.
fn shrink_fixed_passes(scene: &mut serde_json::Map<String, serde_json::Value>) {
    const WIDEST: u64 = 128;
    let Some(passes) = scene.get_mut("PASSES").and_then(|p| p.as_array_mut()) else {
        return;
    };
    for pass in passes.iter_mut().filter_map(|p| p.as_object_mut()) {
        if pass.get("FIXED_SIZE").and_then(serde_json::Value::as_bool) != Some(true) {
            continue;
        }
        let size = |key: &str| pass.get(key).and_then(serde_json::Value::as_u64);
        let (Some(mut width), Some(mut height)) = (size("WIDTH"), size("HEIGHT")) else {
            continue;
        };
        while width > WIDEST {
            width /= 2;
            height = (height / 2).max(1);
        }
        pass.insert("WIDTH".to_string(), width.into());
        pass.insert("HEIGHT".to_string(), height.into());
    }
}

/// A copy of a library scene with its CONTROLS stripped.
///
/// A scene with no `CONTROLS` still references their names in its GLSL
/// (`amount`, `tint`), so each control is baked in as a `#define` at its
/// default instead: the scene a community author would have written with
/// the numbers inline. The result has no controls and compiles.
fn strip_controls(source: &Path, name: &str) -> Result<SceneFolder> {
    let original = SceneFolder::load(source)?;
    let mut defines = String::new();
    for control in &original.def.controls {
        let at = |i: usize| control.default.get(i).copied().unwrap_or(0.0);
        let value = match control.kind {
            ControlKind::Color { .. } => format!("vec3({:?}, {:?}, {:?})", at(0), at(1), at(2)),
            ControlKind::Xy(_) => format!("vec2({:?}, {:?})", at(0), at(1)),
            ControlKind::Dropdown { .. } => {
                let index = at(0).round().max(0.0) as usize;
                format!("{:?}", control.values.get(index).copied().unwrap_or(0.0))
            }
            ControlKind::Slider(_)
            | ControlKind::Knob(_)
            | ControlKind::Toggle { .. }
            | ControlKind::Bang(_) => format!("{:?}", at(0)),
        };
        let _ = writeln!(defines, "#define {} {value}", control.name);
    }

    let target = scratch(&format!("stripped-{name}")).join(format!("{name}.synScene"));
    if target.exists() {
        std::fs::remove_dir_all(&target)?;
    }
    copy_dir(source, &target)?;
    let json_path = target.join("scene.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&json_path)?)?;
    if let Some(object) = json.as_object_mut() {
        object.remove("CONTROLS");
        shrink_fixed_passes(object);
    }
    std::fs::write(&json_path, serde_json::to_string_pretty(&json)?)?;
    let files: Vec<String> = original
        .def
        .pass_sources
        .clone()
        .unwrap_or_else(|| vec!["main.glsl".to_string()]);
    let mut seen = Vec::new();
    for file in files {
        if seen.contains(&file) {
            continue;
        }
        let path = target.join(&file);
        let text = std::fs::read_to_string(&path)?;
        std::fs::write(&path, format!("{defines}{text}"))?;
        seen.push(file);
    }
    let stripped = SceneFolder::load(&target)?;
    if !stripped.def.controls.is_empty() {
        bail!("{name}: the stripped copy still has controls");
    }
    Ok(stripped)
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// One scene's outcome in one dialect, for the results table.
struct Outcome {
    scene: String,
    dialect: String,
    candidates: usize,
    kept: Vec<String>,
    top: f32,
    fidelity: f32,
}

/// Checks everything that must hold for any generated scene.
fn check(folder: &SceneFolder, generated: &Generated, options: &Options) -> Result<()> {
    let name = &folder.def.title;
    let report = &generated.report;
    assert!(
        report.kept.len() <= options.keep,
        "{name}: more controls than --keep"
    );

    // Names: legal, unique by the script API's rule, not reserved, and not
    // the Strobe group's.
    let mut seen = BTreeMap::new();
    for control in &generated.folder.def.controls {
        let key = strobe_scene::names::normalize(&control.name);
        assert!(
            seen.insert(key, control.name.clone()).is_none(),
            "{name}: duplicate control name {}",
            control.name
        );
    }
    for kept in &report.kept {
        assert!(
            is_glsl_identifier(kept),
            "{name}: `{kept}` is not an identifier"
        );
        assert!(!is_reserved(kept), "{name}: `{kept}` is reserved");
        assert!(
            !kept.starts_with("st_"),
            "{name}: `{kept}` looks like a Strobe control"
        );
    }

    // Each kept control measured above the threshold, and sits in a group.
    for row in report.candidates.iter().filter(|c| c.is_kept()) {
        let score = row
            .score
            .ok_or_else(|| anyhow!("{name}: kept without a score"))?;
        assert!(
            score >= options.score.threshold,
            "{name}: `{:?}` kept at {score}, below the threshold",
            row.name
        );
        assert!(row.name.is_some(), "{name}: a kept candidate has a name");
    }
    for row in &report.candidates {
        if let Verdict::Broken { .. } | Verdict::Dead = row.verdict {
            assert!(
                !row.is_kept(),
                "{name}: dead or broken candidates are not kept"
            );
        }
    }

    // The rewrite is faithful (the engine drops a control that is not,
    // D259) and moved no line.
    let fidelity = report.fidelity.unwrap_or(0.0);
    assert!(
        fidelity <= strobe_autocontrol::FIDELITY_LIMIT,
        "{name}: at its defaults the rewrite differs from the original by {fidelity}"
    );
    let before = Sources::from_folder(folder);
    for (file, text) in generated.sources.iter() {
        let original = before
            .text(file)
            .ok_or_else(|| anyhow!("{name}: {file} vanished"))?;
        assert_eq!(
            text.lines().count(),
            original.lines().count(),
            "{name}: {file} changed length"
        );
    }
    Ok(())
}

/// Independent of the scores in the report: render the finished scene with
/// each generated control moved and require the picture to move.
fn controls_move_the_picture(
    gl: &strobe_gfx::gl::Gl,
    caps: &Caps,
    generated: &Generated,
    options: &Options,
) -> Result<()> {
    let folder = &generated.folder;
    let first_new = folder.def.controls.len() - generated.control_lines.len();
    let mut rig = Rig::new(gl, caps, folder, options.score)?;
    let baseline = rig.render(&[])?;
    for (offset, line) in generated.control_lines.iter().enumerate() {
        let index = first_new + offset;
        let Some(control) = folder.def.controls.get(index) else {
            bail!("control {index} missing for {line}");
        };
        if control.group.as_deref() == Some("Audio") {
            continue; // an audio amount: tested separately
        }
        // Move every component of the control to each end of its range; at
        // least one end must change the picture (more loop iterations than
        // the scene can use, for example, change nothing).
        let mut change = 0.0_f32;
        for end in [&control.min, &control.max] {
            let target: Vec<f32> = end.iter().take(control.dims()).copied().collect();
            let moved = rig.render(&[(index, target)])?;
            change = change.max(difference(&baseline, &moved));
        }
        assert!(
            change > 0.0005,
            "{}: moving `{}` across its range changed nothing ({change})",
            folder.def.title,
            control.name
        );
    }
    Ok(())
}

/// Runs the engine on a scene in `api`, twice on desktop (determinism).
fn run_scene(
    folder: &SceneFolder,
    api: Api,
    options: &Options,
) -> Result<Option<(Generated, Outcome)>> {
    let Some(headless) = context(api)? else {
        return Ok(None);
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let generated = generate(gl, &caps, folder, options)
        .with_context(|| format!("{} in {api:?}", folder.def.title))?;
    check(folder, &generated, options)?;
    if api == Api::DesktopCore33 && !generated.control_lines.is_empty() {
        controls_move_the_picture(gl, &caps, &generated, options)?;
    }
    let again = generate(gl, &caps, folder, options)?;
    assert_eq!(
        generated.report, again.report,
        "{}: two runs must give an identical report ({api:?})",
        folder.def.title
    );
    assert_eq!(
        generated.control_lines, again.control_lines,
        "{}: and identical controls",
        folder.def.title
    );
    assert_eq!(
        generated.sources, again.sources,
        "{}: and identical GLSL",
        folder.def.title
    );
    let report = &generated.report;
    let top = report
        .candidates
        .iter()
        .filter(|c| c.is_kept())
        .filter_map(|c| c.score)
        .fold(0.0_f32, f32::max);
    let outcome = Outcome {
        scene: folder.def.title.clone(),
        dialect: format!("{api:?}"),
        candidates: report.candidates.len(),
        kept: report.kept.clone(),
        top,
        fidelity: report.fidelity.unwrap_or(0.0),
    };
    Ok(Some((generated, outcome)))
}

fn write_results(tag: &str, outcomes: &[Outcome]) -> Result<()> {
    let mut table = String::from(
        "| scene | dialect | candidates | kept | top score | fidelity |\n|---|---|---|---|---|---|\n",
    );
    for o in outcomes {
        let _ = writeln!(
            table,
            "| {} | {} | {} | {} ({}) | {:.4} | {:.5} |",
            o.scene,
            o.dialect,
            o.candidates,
            o.kept.len(),
            o.kept.join(", "),
            o.top,
            o.fidelity
        );
    }
    let path = scratch(tag).with_extension("md");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, table)?;
    Ok(())
}

#[test]
fn every_shadertoy_fixture_gets_controls_in_both_dialects_or_a_documented_reason() -> Result<()> {
    let options = Options::default();
    let mut outcomes = Vec::new();
    let mut ran_any = false;
    for (name, path) in fixtures()? {
        let folder = import(&name, &path)?;
        let mut kept_by_dialect = Vec::new();
        for api in BOTH {
            let Some((generated, outcome)) = run_scene(&folder, api, &options)? else {
                continue;
            };
            ran_any = true;
            let documented = NO_CONTROLS.iter().find(|(stem, _)| *stem == name);
            match documented {
                Some((_, why)) => assert!(
                    generated.report.kept.is_empty(),
                    "{name} ({api:?}) is documented as having nothing tunable ({why}) but got {:?}",
                    generated.report.kept
                ),
                None => assert!(
                    !generated.report.kept.is_empty(),
                    "{name} ({api:?}): expected at least one control, got none; candidates: {}",
                    generated.report.detail()
                ),
            }
            kept_by_dialect.push(generated.report.kept.clone());
            outcomes.push(outcome);
        }
        if let [desktop, gles] = &kept_by_dialect[..] {
            assert_eq!(
                desktop, gles,
                "{name}: both dialects keep the same controls"
            );
        }
    }
    if ran_any {
        write_results("results-fixtures", &outcomes)?;
    }
    Ok(())
}

/// How many library scenes have a test of their own. One test held every
/// scene and ran for about three minutes on CI's llvmpipe (D854); fifteen
/// shards of two were then the longest tests of the Linux job, each over
/// a minute, uneven by what its scenes were. A test for each scene lets the
/// runner start the heaviest first and fill the cores with the rest (D1134).
const LIBRARY_TESTS: usize = 30;

/// A test for each library scene, by its place in `scenes/` in name order.
macro_rules! library_scene_tests {
    ($($name:ident => $index:literal),+ $(,)?) => {
        $(
            #[test]
            fn $name() -> Result<()> {
                library_scene($index)
            }
        )+
        const _: () = {
            let indices = [$($index),+];
            assert!(
                indices.len() == LIBRARY_TESTS,
                "LIBRARY_TESTS counts the tests below"
            );
            let mut i = 0;
            while i < indices.len() {
                assert!(indices[i] == i, "the library tests are in order");
                i += 1;
            }
        };
    };
}

library_scene_tests! {
    library_scene_00_gets_controls_in_both_dialects => 0,
    library_scene_01_gets_controls_in_both_dialects => 1,
    library_scene_02_gets_controls_in_both_dialects => 2,
    library_scene_03_gets_controls_in_both_dialects => 3,
    library_scene_04_gets_controls_in_both_dialects => 4,
    library_scene_05_gets_controls_in_both_dialects => 5,
    library_scene_06_gets_controls_in_both_dialects => 6,
    library_scene_07_gets_controls_in_both_dialects => 7,
    library_scene_08_gets_controls_in_both_dialects => 8,
    library_scene_09_gets_controls_in_both_dialects => 9,
    library_scene_10_gets_controls_in_both_dialects => 10,
    library_scene_11_gets_controls_in_both_dialects => 11,
    library_scene_12_gets_controls_in_both_dialects => 12,
    library_scene_13_gets_controls_in_both_dialects => 13,
    library_scene_14_gets_controls_in_both_dialects => 14,
    library_scene_15_gets_controls_in_both_dialects => 15,
    library_scene_16_gets_controls_in_both_dialects => 16,
    library_scene_17_gets_controls_in_both_dialects => 17,
    library_scene_18_gets_controls_in_both_dialects => 18,
    library_scene_19_gets_controls_in_both_dialects => 19,
    library_scene_20_gets_controls_in_both_dialects => 20,
    library_scene_21_gets_controls_in_both_dialects => 21,
    library_scene_22_gets_controls_in_both_dialects => 22,
    library_scene_23_gets_controls_in_both_dialects => 23,
    library_scene_24_gets_controls_in_both_dialects => 24,
    library_scene_25_gets_controls_in_both_dialects => 25,
    library_scene_26_gets_controls_in_both_dialects => 26,
    library_scene_27_gets_controls_in_both_dialects => 27,
    library_scene_28_gets_controls_in_both_dialects => 28,
    library_scene_29_gets_controls_in_both_dialects => 29,
}

#[test]
fn every_library_scene_has_its_own_test() -> Result<()> {
    let scenes = library_scenes()?.len();
    assert!(
        scenes <= LIBRARY_TESTS,
        "{scenes} library scenes are more than the {LIBRARY_TESTS} tests: add a \
         `library_scene_NN_gets_controls_in_both_dialects` line to `library_scene_tests!` \
         for each new one and raise LIBRARY_TESTS"
    );
    Ok(())
}

/// The library scene at `index`, with its controls stripped, gets controls
/// in both dialects, and the same ones in each.
fn library_scene(index: usize) -> Result<()> {
    let options = Options::default();
    let Some(dir) = library_scenes()?.into_iter().nth(index) else {
        // The library is smaller than its tests: nothing to check here, and
        // `every_library_scene_has_its_own_test` is what notices the other way.
        return Ok(());
    };
    let name = strobe_scene::load::folder_title(&dir);
    let folder = strip_controls(&dir, &name)?;
    let mut outcomes = Vec::new();
    let mut kept_by_dialect = Vec::new();
    for api in BOTH {
        let Some((generated, outcome)) = run_scene(&folder, api, &options)? else {
            continue;
        };
        assert!(
            !generated.report.kept.is_empty(),
            "{name} ({api:?}): a library scene must get at least one control; {}",
            generated.report.detail()
        );
        kept_by_dialect.push(generated.report.kept.clone());
        outcomes.push(outcome);
    }
    if let [desktop, gles] = &kept_by_dialect[..] {
        assert_eq!(
            desktop, gles,
            "{name}: both dialects keep the same controls"
        );
    }
    if !outcomes.is_empty() {
        write_results(&format!("results-library-{index:02}"), &outcomes)?;
    }
    Ok(())
}

#[test]
fn a_scene_with_authored_controls_is_refused_unless_merging() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let dir = manifest().join("../../scenes/02-plasma-pulse.synScene");
    let folder = SceneFolder::load(&dir)?;
    assert!(
        !authored_controls(&folder.def).is_empty(),
        "plasma-pulse ships with controls"
    );

    match generate(gl, &caps, &folder, &Options::default()) {
        Err(GenerateError::Authored { count, .. }) => {
            assert_eq!(count, 4, "it names how many controls it found");
        }
        other => bail!("expected a refusal, got {:?}", other.map(|g| g.report.kept)),
    }

    let options = Options {
        merge: true,
        ..Options::default()
    };
    let merged = generate(gl, &caps, &folder, &options)?;
    let authored: Vec<&str> = folder
        .def
        .controls
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    let after: Vec<&str> = merged
        .folder
        .def
        .controls
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(
        &after[..authored.len()],
        &authored[..],
        "the authored controls come first and are untouched"
    );
    assert!(
        after.len() > authored.len(),
        "and at least one new control was added: {after:?}"
    );
    let mut unique = after.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), after.len(), "no name is repeated: {after:?}");
    Ok(())
}

#[test]
fn an_import_with_only_the_strobe_group_is_not_treated_as_authored() -> Result<()> {
    let (name, path) = fixtures()?
        .into_iter()
        .find(|(name, _)| name == "ring_tunnel")
        .ok_or_else(|| anyhow!("ring_tunnel fixture"))?;
    let folder = import(&name, &path)?;
    assert_eq!(folder.def.controls.len(), 5, "the five st_ controls");
    assert!(
        authored_controls(&folder.def).is_empty(),
        "the Strobe group is not authored"
    );
    Ok(())
}

#[test]
fn the_result_is_written_as_a_new_folder_and_the_source_is_never_touched() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let (name, path) = fixtures()?
        .into_iter()
        .find(|(name, _)| name == "voronoi_cells")
        .ok_or_else(|| anyhow!("voronoi_cells fixture"))?;
    let folder = import(&name, &path)?;
    let generated = generate(gl, &caps, &folder, &Options::default())?;
    assert!(
        !generated.control_lines.is_empty(),
        "controls were generated"
    );

    let snapshot = |dir: &Path| -> Result<BTreeMap<String, String>> {
        let mut files = BTreeMap::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                files.insert(
                    entry.file_name().to_string_lossy().into_owned(),
                    std::fs::read_to_string(entry.path()).unwrap_or_default(),
                );
            }
        }
        Ok(files)
    };
    let before = snapshot(&folder.dir)?;

    let library = scratch("written");
    if library.exists() {
        std::fs::remove_dir_all(&library)?;
    }
    let written = write_scene(&folder.dir, &library, &generated, false)?;
    assert!(
        written.ends_with(format!(
            "{}-auto.synScene",
            strobe_scene::load::folder_title(&folder.dir)
        )),
        "named beside the source: {}",
        written.display()
    );
    assert_eq!(
        before,
        snapshot(&folder.dir)?,
        "the source folder is unchanged"
    );

    // The copy loads, carries the new controls after the old ones, and the
    // rest of the scene (the SOURCE block, the clock pass, images) came along.
    let loaded = SceneFolder::load(&written)?;
    assert_eq!(
        loaded.def.controls.len(),
        folder.def.controls.len() + generated.control_lines.len(),
        "authored plus generated"
    );
    assert!(
        loaded.def.source.is_some(),
        "the import's SOURCE block survived"
    );
    assert!(
        written.join("passes/st_clock.glsl").is_file(),
        "supporting files were copied"
    );
    assert!(
        std::fs::read_to_string(written.join("scene.json"))?.contains("\"SOURCE\""),
        "scene.json keeps its other keys"
    );

    // It plays: the loaded copy compiles and draws what the engine said.
    let mut rig = Rig::new(gl, &caps, &loaded, ScoreOptions::default())?;
    let drawn = rig.render(&[])?;
    let mut original = Rig::new(gl, &caps, &folder, ScoreOptions::default())?;
    let expected = original.render(&[])?;
    assert!(
        difference(&drawn, &expected) <= 0.002,
        "the written scene draws the original at its defaults"
    );

    // Refuses to overwrite without being asked, and never targets the source.
    assert!(
        write_scene(&folder.dir, &library, &generated, false).is_err(),
        "an existing result is not overwritten silently"
    );
    write_scene(&folder.dir, &library, &generated, true)?;
    let in_place = folder
        .dir
        .parent()
        .ok_or_else(|| anyhow!("fixture has a parent"))?;
    let renamed = in_place.join(format!(
        "{}-auto.synScene",
        strobe_scene::load::folder_title(&folder.dir)
    ));
    assert_ne!(
        renamed, folder.dir,
        "the destination name never equals the source"
    );
    Ok(())
}

#[test]
fn audio_bindings_are_generated_off_and_do_nothing_until_raised() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let (name, path) = fixtures()?
        .into_iter()
        .find(|(name, _)| name == "voronoi_cells")
        .ok_or_else(|| anyhow!("voronoi_cells fixture"))?;
    let folder = import(&name, &path)?;

    let plain = generate(gl, &caps, &folder, &Options::default())?;
    let bound = generate(
        gl,
        &caps,
        &folder,
        &Options {
            bind_audio: true,
            ..Options::default()
        },
    )?;
    let amounts: Vec<usize> = bound
        .folder
        .def
        .controls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.group.as_deref() == Some("Audio"))
        .map(|(i, _)| i)
        .collect();
    assert!(
        !amounts.is_empty(),
        "bindings were written: {:?}",
        bound.report.suggestions
    );
    for index in &amounts {
        let control = &bound.folder.def.controls[*index];
        assert_eq!(
            control.default[0], 0.0,
            "`{}` defaults to off",
            control.name
        );
    }
    assert!(
        bound.report.suggestions.iter().any(|s| s.expressible),
        "at least one suggestion could be written into the GLSL"
    );
    assert_eq!(
        plain.report.kept, bound.report.kept,
        "the audio amounts are extra controls, not different ones"
    );

    // At 0 the bound scene draws exactly what the plain one does.
    let mut plain_rig = Rig::new(gl, &caps, &plain.folder, ScoreOptions::default())?;
    let mut bound_rig = Rig::new(gl, &caps, &bound.folder, ScoreOptions::default())?;
    let off = bound_rig.render(&[])?;
    assert!(
        difference(&plain_rig.render(&[])?, &off) <= 0.0005,
        "audio amount 0 is the same picture"
    );
    // Raised, the music moves it.
    let raised = bound_rig.render(&[(amounts[0], vec![1.0])])?;
    assert!(
        difference(&off, &raised) > 0.0005,
        "raising `{}` makes the picture follow the band",
        bound.folder.def.controls[amounts[0]].name
    );
    Ok(())
}

#[test]
fn candidates_that_break_the_compile_are_dropped_not_fatal() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    // `W` sizes an array through another macro, which the scan cannot see; a
    // uniform there does not compile, so the engine must drop it and still
    // offer the colour.
    let target = scratch("breaks").join("breaks.synScene");
    if target.exists() {
        std::fs::remove_dir_all(&target)?;
    }
    std::fs::create_dir_all(&target)?;
    std::fs::write(
        target.join("main.glsl"),
        "#define W 4.0\n#define SIZE (W + 4.0)\nfloat table[int(SIZE)];\n\
         vec4 renderMain() {\n    table[0] = W * 0.1;\n    vec3 c = vec3(0.9, 0.4, 0.1);\n    return vec4(c * (0.5 + 0.5 * sin(TIME)) + table[0], 1.0);\n}\n",
    )?;
    std::fs::write(target.join("scene.json"), "{}")?;
    let folder = SceneFolder::load(&target)?;
    let generated = generate(gl, &caps, &folder, &Options::default())?;
    let dropped = generated
        .report
        .candidates
        .iter()
        .filter(|c| matches!(c.verdict, Verdict::DoesNotCompile { .. }))
        .count();
    assert!(dropped >= 1, "{}", generated.report.detail());
    assert!(
        generated.report.kept.iter().any(|n| n.contains("color")),
        "the colour survives: {:?}",
        generated.report.kept
    );
    Ok(())
}

/// A float buffer of a literal size that no render-size change would touch,
/// filled by a march with an early `break` through a repeating field (the
/// shape that made one driver's two renders of the same frame differ, D875),
/// then read five times by the final pass.
const MARCH_JSON: &str = r#"{
    "TITLE": "March probe",
    "CREDIT": "Strobe",
    "CONTROLS": [],
    "PASSES": [ { "TARGET": "marchTex", "FLOAT": true, "WIDTH": 352, "HEIGHT": 198 } ]
}"#;

const MARCH_GLSL: &str = "\
float field(vec3 p) {
    p.z = mod(p.z, 0.02) - 0.01;
    float d = 1000.0;
    for (int i = 0; i < 4; i++) {
        vec3 q = p + vec3(0.3 + 0.07 * float(i), 0.05 * sin(float(i) * 2.0), 0.0);
        d = min(d, length(max(abs(q) - vec3(0.2, 0.01, 0.01), 0.0)));
    }
    return d;
}

vec4 renderMain(void) {
    if (PASSINDEX == 0) {
        vec2 p = (_xy * 2.0 - RENDERSIZE) / RENDERSIZE.y;
        vec3 ray = normalize(vec3(p, 1.0));
        float depth = 0.1;
        float steps = 0.0;
        float glow = 0.0;
        bool hit = false;
        for (int i = 0; i < 80; i++) {
            float d = field(depth * ray);
            if (d < 0.0005) {
                hit = true;
                break;
            }
            glow += 0.01 / sqrt(d);
            depth += d * 0.04;
            steps += 1.0;
        }
        return vec4(1.0 - steps / 80.0, depth, hit ? 1.0 : 0.0, glow);
    }
    vec2 px = vec2(1.0) / vec2(352.0, 198.0);
    vec4 a = texture(marchTex, _uv) * 6.0 + texture(marchTex, _uv + vec2(px.x, 0.0))
        + texture(marchTex, _uv - vec2(px.x, 0.0)) + texture(marchTex, _uv + vec2(0.0, px.y))
        + texture(marchTex, _uv - vec2(0.0, px.y));
    a /= 10.0;
    return vec4(a.r, a.g * 0.5, clamp(a.a / 12.0, 0.0, 1.0), 1.0);
}
";

#[test]
fn a_scene_with_a_float_buffer_and_a_breaking_march_renders_the_same_every_time() -> Result<()> {
    for api in BOTH {
        let Some(headless) = context(api)? else {
            continue;
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let target = scratch("march").join("march.synScene");
        if target.exists() {
            std::fs::remove_dir_all(&target)?;
        }
        std::fs::create_dir_all(&target)?;
        std::fs::write(target.join("scene.json"), MARCH_JSON)?;
        std::fs::write(target.join("main.glsl"), MARCH_GLSL)?;
        let folder = SceneFolder::load(&target)?;
        let options = Options::default();
        let first = generate(gl, &caps, &folder, &options)?;
        let second = generate(gl, &caps, &folder, &options)?;
        assert!(
            !first.report.unstable && first.report.noise == 0.0,
            "{api:?}: the original's renders differ by {}",
            first.report.noise
        );
        assert_eq!(
            first.report.detail(),
            second.report.detail(),
            "{api:?}: two runs give one report"
        );
    }
    Ok(())
}

#[test]
fn a_scene_that_does_not_compile_is_reported_not_measured() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let target = scratch("broken").join("broken.synScene");
    if target.exists() {
        std::fs::remove_dir_all(&target)?;
    }
    std::fs::create_dir_all(&target)?;
    std::fs::write(
        target.join("main.glsl"),
        "vec4 renderMain() { vec3 c = vec3(0.9, 0.4, 0.1); return vec4(c * nope, 1.0); }\n",
    )?;
    std::fs::write(target.join("scene.json"), "{}")?;
    let folder = SceneFolder::load(&target)?;
    match generate(gl, &caps, &folder, &Options::default()) {
        Err(GenerateError::Original(_)) => Ok(()),
        other => bail!(
            "expected the original's compile error, got {:?}",
            other.map(|g| g.report.kept)
        ),
    }
}

#[test]
fn a_review_drops_and_re_ranges_controls_without_measuring_again() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let (name, path) = fixtures()?
        .into_iter()
        .find(|(name, _)| name == "voronoi_cells")
        .ok_or_else(|| anyhow!("voronoi_cells fixture"))?;
    let folder = import(&name, &path)?;
    let generated = generate(gl, &caps, &folder, &Options::default())?;
    let mut choices: Vec<Choice> = generated
        .report
        .candidates
        .iter()
        .filter(|c| matches!(c.verdict, Verdict::Kept { .. }))
        .filter_map(|c| {
            Some(Choice {
                candidate: c.id,
                name: c.name.clone()?,
                context: c.context.clone(),
                min: c.min.first().copied().unwrap_or(0.0),
                max: c.max.first().copied().unwrap_or(1.0),
            })
        })
        .collect();
    if choices.len() < 2 {
        bail!(
            "voronoi_cells kept {} control(s); the test needs two",
            choices.len()
        );
    }
    let dropped = choices.remove(0);
    let slider = choices
        .iter_mut()
        .find(|c| {
            generated.report.candidates.iter().any(|r| {
                r.id == c.candidate && r.value_type != strobe_autocontrol::ValueType::Colour
            })
        })
        .ok_or_else(|| anyhow!("no slider left to re-range"))?;
    slider.min = -3.0;
    slider.max = 7.5;
    let ranged = slider.name.clone();

    let reviewed = rewrite_chosen(&folder, &choices)?;
    assert_eq!(
        reviewed.control_lines.len(),
        choices.len(),
        "one control per choice"
    );
    assert!(
        !reviewed
            .control_lines
            .iter()
            .any(|line| line.contains(&format!("\"{}\"", dropped.name))),
        "the dropped control is gone"
    );
    let line = reviewed
        .control_lines
        .iter()
        .find(|line| line.contains(&format!("\"{ranged}\"")))
        .ok_or_else(|| anyhow!("the re-ranged control is missing"))?;
    assert!(
        line.contains("\"MIN\": -3.0") && line.contains("\"MAX\": 7.5"),
        "the chosen range is written: {line}"
    );

    // It compiles and, at its defaults, still draws the original.
    let mut rig = Rig::new(gl, &caps, &reviewed.folder, ScoreOptions::default())?;
    let drawn = rig.render(&[])?;
    let mut original = Rig::new(gl, &caps, &folder, ScoreOptions::default())?;
    let expected = original.render(&[])?;
    assert!(
        difference(&drawn, &expected) <= 0.002,
        "the reviewed scene draws the original at its defaults"
    );

    // A choice that no longer matches the code is refused.
    let mut stale = choices.clone();
    if let Some(first) = stale.first_mut() {
        first.context = "float nothing = 0.0;".to_string();
    }
    assert!(
        matches!(
            rewrite_chosen(&folder, &stale),
            Err(strobe_autocontrol::ChoiceError::Changed(_))
        ),
        "a changed source is refused, not guessed at"
    );

    // A control renamed in the review (D246) is written under its new name
    // everywhere, and the scene still compiles and draws the original.
    let mut renamed = choices.clone();
    let Some(first) = renamed.first_mut() else {
        bail!("no choice to rename");
    };
    let old = std::mem::replace(&mut first.name, "cell_glow".to_string());
    let reviewed = rewrite_chosen(&folder, &renamed)?;
    assert!(
        reviewed
            .control_lines
            .iter()
            .any(|line| line.contains("\"cell_glow\"")),
        "the new name is the control's"
    );
    assert!(
        !reviewed
            .control_lines
            .iter()
            .any(|line| line.contains(&format!("\"{old}\""))),
        "the old name is gone"
    );
    let mut rig = Rig::new(gl, &caps, &reviewed.folder, ScoreOptions::default())?;
    let drawn = rig.render(&[])?;
    assert!(
        difference(&drawn, &expected) <= 0.002,
        "the renamed scene compiles and draws the original at its defaults"
    );

    // Names that cannot be declared are refused with the reason.
    // Not an identifier, a GLSL type, an SSF uniform, and a function the
    // scene itself defines.
    for bad in ["2fast", "vec3", "TIME", "renderMain"] {
        let mut wrong = choices.clone();
        if let Some(first) = wrong.first_mut() {
            first.name = bad.to_string();
        }
        assert!(
            matches!(
                rewrite_chosen(&folder, &wrong),
                Err(strobe_autocontrol::ChoiceError::Name(..))
            ),
            "{bad} is refused as a control name"
        );
    }
    let mut twice = choices.clone();
    if let [first, second, ..] = twice.as_mut_slice() {
        second.name = first.name.clone();
    }
    assert!(
        matches!(
            rewrite_chosen(&folder, &twice),
            Err(strobe_autocontrol::ChoiceError::Name(..))
        ),
        "two controls cannot share a name"
    );
    Ok(())
}

/// A scene folder written from `(file, text)` pairs into this test's
/// scratch directory, then loaded.
fn scene_from(tag: &str, files: &[(&str, &str)]) -> Result<SceneFolder> {
    let target = scratch(tag).join(format!("{tag}.synScene"));
    if target.exists() {
        std::fs::remove_dir_all(&target)?;
    }
    std::fs::create_dir_all(&target)?;
    for (file, text) in files {
        std::fs::write(target.join(file), text)?;
    }
    if !files.iter().any(|(file, _)| *file == "scene.json") {
        std::fs::write(target.join("scene.json"), "{}")?;
    }
    Ok(SceneFolder::load(&target)?)
}

// T26 finding 1: a scripted scene was refused because the uniforms its
// script creates were undeclared. Original fixture: the script publishes a
// float, a vec2 and a family of computed names, all read by the GLSL.
#[test]
fn a_scripted_scene_compiles_with_the_uniforms_its_script_creates() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let folder = scene_from(
        "scripted",
        &[
            (
                "script.js",
                "var t = 0;\n\
                 function update(dt) {\n\
                 \x20 t += dt * (1 + syn_BassLevel);\n\
                 \x20 setUniform('script_time', t);\n\
                 \x20 setUniform(\"beat_pos\", Math.sin(t), Math.cos(t));\n\
                 \x20 for (var i = 0; i < 2; i++) { setUniform('band_' + i, syn_Level * i); }\n\
                 }\n",
            ),
            (
                "main.glsl",
                "vec4 renderMain() {\n\
                 \x20   float wave = sin(_uv.x * 7.0 + script_time + TIME * 0.6);\n\
                 \x20   vec3 tint = vec3(0.9, 0.45, 0.2);\n\
                 \x20   vec2 shift = beat_pos * 0.1 + vec2(band_0, band_1);\n\
                 \x20   return vec4(tint * (0.5 + 0.5 * wave) + shift.x, 1.0);\n\
                 }\n",
            ),
        ],
    )?;
    assert!(folder.script.is_some(), "the fixture has a script");
    let names: Vec<String> = strobe_autocontrol::script::uniforms(&folder)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        names,
        vec!["script_time", "beat_pos", "band_0", "band_1"],
        "found by reading the script"
    );
    let generated = generate(gl, &caps, &folder, &Options::default())
        .context("a scripted scene must not be refused")?;
    check(&folder, &generated, &Options::default())?;
    assert!(
        !generated.report.kept.is_empty(),
        "controls were generated: {}",
        generated.report.detail()
    );
    // The written copy still compiles with the script's uniforms declared.
    let mut rig = Rig::new(gl, &caps, &generated.folder, ScoreOptions::default())?;
    let drawn = rig.render(&[])?;
    assert!(
        !strobe_autocontrol::score::is_black(&drawn),
        "the rewritten scripted scene draws"
    );
    Ok(())
}

/// A script that publishes `gain = 1`, standing in for strobe-script (which
/// the engine cannot link, it builds for the browser): the host's job is to
/// hand back the uniforms' values.
struct FixedGain {
    values: Vec<[f32; 4]>,
    fault: bool,
}

impl ScriptFeed for FixedGain {
    fn frame(
        &mut self,
        _time: f32,
        _dt: f32,
        _frame: u64,
        _audio: &[f32],
        _controls: &mut strobe_scene::control::ControlBank,
    ) -> &[[f32; 4]] {
        &self.values
    }

    fn faulted(&self) -> bool {
        self.fault
    }
}

/// A scene whose picture the script drives: a `gain` the script sets scales
/// the tint, so with the script's uniform at zero the picture is black.
fn gain_scene(base: &str) -> Result<SceneFolder> {
    scene_from(
        "gain",
        &[
            (
                "script.js",
                "function update(dt) { setUniform('gain', 1.0); }\n",
            ),
            (
                "main.glsl",
                &format!(
                    "vec4 renderMain() {{\n\
                     \x20   vec3 tint = vec3(0.9, 0.45, 0.2);\n\
                     \x20   return vec4({base} + tint * gain * (0.5 + 0.5 * _uv.x), 1.0);\n\
                     }}\n"
                ),
            ),
        ],
    )
}

fn kept_names(generated: &Generated) -> Vec<String> {
    generated.report.kept.clone()
}

// I-03, LIGHTNING 2026-12-19: 11 scripted Synesthesia scenes kept nothing,
// every candidate "dead", because scoring left the script's uniforms at zero.
// With the script run, the picture it drives responds to a literal.
#[test]
fn a_script_driven_picture_is_measured_with_the_script_run() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let folder = gain_scene("vec3(0.0)")?;
    let options = Options::default();

    // Not run: the picture is black, so nothing is measured, and no
    // candidate is called dead.
    let unrun = generate(gl, &caps, &folder, &options)?;
    assert!(
        unrun.report.not_measured.is_some() && unrun.report.kept.is_empty(),
        "an unrun script is not measured: {}",
        unrun.report.detail()
    );
    assert!(
        unrun
            .report
            .candidates
            .iter()
            .all(|c| c.verdict == Verdict::NotScored),
        "not measured, never dead: {}",
        unrun.report.detail()
    );

    // Run: the colour moves the picture.
    let script: ScriptFactory = Rc::new(|_controls, _extras| {
        Some(Box::new(FixedGain {
            values: vec![[1.0, 0.0, 0.0, 0.0]],
            fault: false,
        }) as Box<dyn ScriptFeed>)
    });
    let run = generate_scripted(gl, &caps, &folder, &options, script)?;
    assert!(
        run.report.not_measured.is_none(),
        "measured: {}",
        run.report.detail()
    );
    assert!(
        kept_names(&run).iter().any(|name| name.contains("color")),
        "the tint became a control: {}",
        run.report.detail()
    );
    Ok(())
}

// A script that cannot start, or that faults, leaves a lit picture whose
// literals read dead only because the script did nothing.
#[test]
fn a_script_that_cannot_run_makes_dead_candidates_not_measured() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    // A grey floor keeps the picture lit with the script's gain at zero.
    let folder = gain_scene("vec3(0.3)")?;
    let options = Options::default();
    let cases: [(&str, ScriptFactory); 2] = [
        ("cannot start", Rc::new(|_controls, _extras| None)),
        (
            "faults",
            Rc::new(|_controls, _extras| {
                Some(Box::new(FixedGain {
                    values: Vec::new(),
                    fault: true,
                }) as Box<dyn ScriptFeed>)
            }),
        ),
    ];
    for (what, script) in cases {
        let generated = generate_scripted(gl, &caps, &folder, &options, script)?;
        assert!(
            generated.report.not_measured.is_some(),
            "{what}: says it was not measured: {}",
            generated.report.detail()
        );
        assert!(
            generated
                .report
                .candidates
                .iter()
                .all(|c| c.verdict != Verdict::Dead),
            "{what}: nothing is called dead: {}",
            generated.report.detail()
        );
    }
    Ok(())
}

// T26 finding 1: two scenes whose own GLSL was broken reported "0
// candidates". With nothing to measure the original is still compiled.
#[test]
fn a_broken_scene_with_no_candidates_is_an_error_not_an_empty_report() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let folder = scene_from(
        "broken-empty",
        &[("main.glsl", "vec4 renderMain() { return vec4(nope); }\n")],
    )?;
    match generate(gl, &caps, &folder, &Options::default()) {
        Err(error @ GenerateError::Original(_)) => {
            assert!(
                error
                    .to_string()
                    .contains("original scene does not compile"),
                "the message says so: {error}"
            );
            Ok(())
        }
        other => bail!(
            "expected the original's compile error, got {:?}",
            other.map(|g| g.report.summary())
        ),
    }
}

// T26 finding 5: 28 loop bounds and 6 FAR distances were kept, and many
// controls had a tiny effect next to the scene's strongest.
#[test]
fn one_quality_control_at_most_and_nothing_weak_next_to_the_strongest() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let folder = scene_from(
        "quality",
        &[(
            "main.glsl",
            "#define FAR 2.0\n\
             vec4 renderMain() {\n\
             \x20   float a = 0.0;\n\
             \x20   for (int i = 0; i < 20; i++) { a += 0.02; }\n\
             \x20   float b = 0.0;\n\
             \x20   for (int j = 0; j < 12; j++) { b += 0.03; }\n\
             \x20   float d = min(length(_uvc) * 3.0, FAR) / FAR;\n\
             \x20   float faint = 0.01 * sin(_uv.x * 4.0);\n\
             \x20   vec3 base = vec3(0.9, 0.4, 0.1);\n\
             \x20   return vec4(base * a + vec3(b * d) + faint, 1.0);\n\
             }\n",
        )],
    )?;
    let options = Options::default();
    let generated = generate(gl, &caps, &folder, &options)?;
    check(&folder, &generated, &options)?;
    let report = &generated.report;
    let quality_kept = report
        .candidates
        .iter()
        .filter(|c| c.is_kept() && c.group == strobe_autocontrol::Group::Quality)
        .count();
    assert_eq!(
        quality_kept,
        1,
        "exactly one quality control: {}",
        report.detail()
    );
    assert!(
        report
            .candidates
            .iter()
            .any(|c| matches!(c.verdict, Verdict::QualityLimit { .. })),
        "the other loops and FAR were measured and held back: {}",
        report.detail()
    );
    let top = report
        .candidates
        .iter()
        .filter_map(|c| c.score)
        .fold(0.0_f32, f32::max);
    for row in &report.candidates {
        let Some(score) = row.score else { continue };
        let weak = score < strobe_autocontrol::score::weak_floor(top, &options.score);
        assert!(
            !(weak && row.is_kept()),
            "{:?} kept at {score}, weak next to {top}",
            row.name
        );
        if weak && score >= options.score.threshold {
            assert!(
                matches!(row.verdict, Verdict::Weak { .. }),
                "{:?} at {score} is weak, got {:?}",
                row.suggested_name,
                row.verdict
            );
        }
    }
    Ok(())
}

// T26 finding 5: two scenes kept a rewrite whose default picture was not
// the original's. A candidate that changes the default is now dropped.
// The fixture hands the engine a colour whose default is not its literal,
// which is exactly what an unfaithful rewrite looks like from outside.
#[test]
fn a_control_that_changes_the_default_picture_is_dropped() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let folder = scene_from(
        "unfaithful",
        &[(
            "main.glsl",
            "vec4 renderMain() {\n\
             \x20   vec3 sky = vec3(0.2, 0.4, 0.9);\n\
             \x20   vec3 sand = vec3(0.9, 0.7, 0.3);\n\
             \x20   return vec4(mix(sky, sand, _uv.y), 1.0);\n\
             }\n",
        )],
    )?;
    let mut analysis = strobe_autocontrol::analyze(&Sources::from_folder(&folder));
    let sabotaged = analysis
        .candidates
        .iter_mut()
        .find(|c| c.name == "sand_color")
        .ok_or_else(|| anyhow!("the sand colour is a candidate"))?;
    sabotaged.default = vec![0.1, 0.9, 0.2];
    let sabotaged_id = sabotaged.id;
    let generated =
        strobe_autocontrol::generate_from(gl, &caps, &folder, &analysis, &Options::default())?;
    let report = &generated.report;
    let row = report
        .candidates
        .iter()
        .find(|c| c.id == sabotaged_id)
        .ok_or_else(|| anyhow!("the sabotaged row is reported"))?;
    assert!(
        matches!(row.verdict, Verdict::Unfaithful { difference } if difference > strobe_autocontrol::FIDELITY_LIMIT),
        "the colour that changes the default is dropped: {}",
        report.detail()
    );
    assert_eq!(
        report.kept,
        vec!["sky_color".to_string()],
        "the faithful colour stays"
    );
    assert!(
        report
            .fidelity
            .is_some_and(|f| f <= strobe_autocontrol::FIDELITY_LIMIT),
        "and the result is faithful: {:?}",
        report.fidelity
    );
    Ok(())
}

// T26 finding 6: scenes with plain speed and colour literals got no
// candidates. These spellings were invisible to the scan: a speed in a
// `#define` body, `TIME / k`, a colour in a `#define` or a global `const
// vec3`, and a speed inside a helper function.
#[test]
fn speeds_and_colours_in_defines_consts_and_helpers_get_controls() -> Result<()> {
    let Some(headless) = context(Api::DesktopCore33)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let folder = scene_from(
        "misses",
        &[(
            "main.glsl",
            "#define T (TIME * 0.7)\n\
             #define GLOW_COL vec3(0.95, 0.55, 0.2)\n\
             const vec3 DEEP = vec3(0.05, 0.1, 0.35);\n\
             float bands(vec2 p) {\n\
             \x20   return 0.5 + 0.5 * sin(p.y * 9.0 + TIME * 0.9);\n\
             }\n\
             vec4 renderMain() {\n\
             \x20   float r = length(_uvc);\n\
             \x20   float ring = 0.5 + 0.5 * cos(r * 12.0 - T);\n\
             \x20   float drift = sin(_uv.x * 5.0 + TIME / 4.0);\n\
             \x20   vec3 col = mix(DEEP, GLOW_COL, ring * bands(_uv)) + 0.1 * drift;\n\
             \x20   return vec4(col, 1.0);\n\
             }\n",
        )],
    )?;
    let analysis = strobe_autocontrol::analyze(&Sources::from_folder(&folder));
    let literals: Vec<&str> = analysis.candidates.iter().map(|c| c.literal()).collect();
    for wanted in [
        "TIME * 0.7",
        "vec3(0.95, 0.55, 0.2)",
        "vec3(0.05, 0.1, 0.35)",
        "TIME * 0.9",
        "TIME / 4.0",
    ] {
        assert!(
            literals.contains(&wanted),
            "`{wanted}` is a candidate: {literals:?}"
        );
    }
    let options = Options::default();
    let generated = generate(gl, &caps, &folder, &options)?;
    check(&folder, &generated, &options)?;
    controls_move_the_picture(gl, &caps, &generated, &options)?;
    let kept: Vec<(strobe_autocontrol::Group, String)> = generated
        .report
        .candidates
        .iter()
        .filter(|c| c.is_kept())
        .map(|c| (c.group, c.name.clone().unwrap_or_default()))
        .collect();
    assert!(
        kept.iter()
            .any(|(g, _)| *g == strobe_autocontrol::Group::Motion),
        "a speed is kept: {kept:?}"
    );
    assert!(
        kept.iter()
            .any(|(g, _)| *g == strobe_autocontrol::Group::Colour),
        "a colour is kept: {kept:?}"
    );
    Ok(())
}

/// Steps `job` to its end, as the browser's page does.
fn run_stepped(mut job: Job) -> Result<Generated> {
    // Generous: a driver compiling in the background answers "not yet" as
    // often as it is asked.
    for _ in 0..50_000_000_u64 {
        if let Some(generated) = job.step()? {
            return Ok(generated);
        }
    }
    bail!("the job never finished")
}

#[test]
fn a_job_stepped_to_its_end_gives_what_generate_gives_in_both_dialects() -> Result<()> {
    let mut scenes = Vec::new();
    for (name, path) in fixtures()? {
        if name == "ring_tunnel" || name == "swirl_trails" {
            scenes.push((name.clone(), import(&name, &path)?));
        }
    }
    let plasma = manifest().join("../../scenes/02-plasma-pulse.synScene");
    scenes.push((
        "plasma".to_string(),
        strip_controls(&plasma, "plasma-stepped")?,
    ));
    assert_eq!(scenes.len(), 3, "the fixtures are there");
    for api in BOTH {
        let Some(headless) = context(api)? else {
            return Ok(());
        };
        let gl = headless.gl();
        let caps = Caps::from_info(gl.info());
        let options = Options::default();
        for (name, folder) in &scenes {
            let whole = generate(gl, &caps, folder, &options)?;
            let stepped = run_stepped(Job::new(gl, &caps, folder, &options)?)?;
            assert!(!whole.report.kept.is_empty(), "{name}: controls were made");
            assert_eq!(whole.report, stepped.report, "{name}: the same decisions");
            assert_eq!(
                whole.control_lines, stepped.control_lines,
                "{name}: the same controls"
            );
            assert_eq!(whole.sources, stepped.sources, "{name}: the same GLSL");
        }
    }
    Ok(())
}

#[test]
fn a_job_says_how_far_it_has_got_a_candidate_at_a_time() -> Result<()> {
    let Some(headless) = context(Api::Gles30)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let (name, path) = fixtures()?
        .into_iter()
        .find(|(name, _)| name == "ring_tunnel")
        .ok_or_else(|| anyhow!("ring_tunnel fixture"))?;
    let folder = import(&name, &path)?;
    let compiles = gl.shader_compiles();
    let mut job = Job::new(gl, &caps, &folder, &Options::default())?;
    assert_eq!(job.progress().phase, Phase::Preparing, "nothing has run");
    assert_eq!(
        gl.shader_compiles(),
        compiles,
        "making a job compiles nothing"
    );

    let mut last = 0;
    let mut total = 0;
    let mut scoring_steps = 0;
    let mut phases = vec![Phase::Preparing];
    let finished = loop {
        let result = job.step()?;
        let progress = job.progress();
        if let Some(generated) = result {
            break generated;
        }
        if phases.last() != Some(&progress.phase) {
            phases.push(progress.phase);
        }
        if progress.phase == Phase::Scoring {
            scoring_steps += 1;
            assert!(progress.done >= last, "it only goes forward");
            assert!(progress.done <= progress.total, "never past the end");
            last = progress.done;
            total = progress.total;
        }
    };
    assert_eq!(
        phases,
        vec![Phase::Preparing, Phase::Scoring, Phase::Checking],
        "in order"
    );
    assert!(total > 0, "there were candidates to measure");
    assert!(
        scoring_steps > total,
        "at least one step per candidate and more for the baseline: {scoring_steps} for {total}"
    );
    assert!(!finished.report.kept.is_empty(), "and controls came out");
    Ok(())
}

#[test]
fn a_job_dropped_at_any_step_leaves_no_gl_object_behind() -> Result<()> {
    let Some(headless) = context(Api::Gles30)? else {
        return Ok(());
    };
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let (name, path) = fixtures()?
        .into_iter()
        .find(|(name, _)| name == "ring_tunnel")
        .ok_or_else(|| anyhow!("ring_tunnel fixture"))?;
    let folder = import(&name, &path)?;
    let options = Options::default();
    let before = gl.live_objects();

    // A cancel after each number of steps. Spaced out: every step is covered
    // by the first few and the walk is what matters, not each probe.
    let mut stopped_early = 0;
    for steps in (0..400).step_by(7) {
        let mut job = Job::new(gl, &caps, &folder, &options)?;
        let mut ended = false;
        for _ in 0..steps {
            if job.step()?.is_some() {
                ended = true;
                break;
            }
        }
        if !ended {
            stopped_early += 1;
            assert!(
                gl.live_objects() > before || steps == 0,
                "after {steps} step(s) the job holds something to free"
            );
        }
        drop(job);
        assert_eq!(
            gl.live_objects(),
            before,
            "nothing is left after dropping it at step {steps}"
        );
    }
    assert!(stopped_early > 2, "some cancels came before the end");

    // A finished job frees everything too, and one stepped again says so.
    let mut job = Job::new(gl, &caps, &folder, &options)?;
    let mut finished = None;
    for _ in 0..50_000_000_u64 {
        if let Some(generated) = job.step()? {
            finished = Some(generated);
            break;
        }
    }
    assert!(finished.is_some(), "it finished");
    assert_eq!(gl.live_objects(), before, "a finished job holds nothing");
    assert!(
        matches!(job.step(), Err(GenerateError::Ended)),
        "a further step is refused, not a panic"
    );
    Ok(())
}

#[test]
fn a_reviewed_loop_range_keeps_the_hang_cap_and_the_default() -> Result<()> {
    // A reviewer (or a page passing JSON through) can ask for any range;
    // a loop count must still never pass LOOP_CAP, never drop below one
    // iteration, and the range must hold the verified default.
    let (name, path) = fixtures()?
        .into_iter()
        .find(|(name, _)| name == "march_field")
        .ok_or_else(|| anyhow!("march_field fixture"))?;
    let folder = import(&name, &path)?;
    let candidates = strobe_autocontrol::analyze(&Sources::from_folder(&folder)).candidates;
    let lp = candidates
        .iter()
        .find(|c| {
            matches!(
                c.value_type,
                strobe_autocontrol::ValueType::Int | strobe_autocontrol::ValueType::Count
            )
        })
        .ok_or_else(|| anyhow!("march_field has no loop count candidate"))?;
    let default = lp.default.first().copied().unwrap_or(0.0);
    let cap = strobe_autocontrol::candidate::LOOP_CAP.max(default);
    for (min, max) in [(-5.0, 1.0e6), (default * 3.0, default * 4.0)] {
        let choices = [Choice {
            candidate: lp.id,
            name: "march_steps".to_string(),
            context: lp.context.clone(),
            min,
            max,
        }];
        let reviewed = rewrite_chosen(&folder, &choices)?;
        let line = reviewed
            .control_lines
            .first()
            .ok_or_else(|| anyhow!("no control line"))?;
        let value: serde_json::Value = serde_json::from_str(line.trim().trim_end_matches(','))?;
        let got_min = value["MIN"].as_f64().unwrap_or(f64::NAN) as f32;
        let got_max = value["MAX"].as_f64().unwrap_or(f64::NAN) as f32;
        assert!(
            got_max <= cap && got_min >= 1.0,
            "asked {min}..{max}: {got_min}..{got_max} must stay inside 1..{cap}"
        );
        assert!(
            (got_min..=got_max).contains(&default),
            "asked {min}..{max}: {got_min}..{got_max} must hold the default {default}"
        );
    }
    Ok(())
}

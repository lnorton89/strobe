// ============================================================================
// Module:       convert (integration test)
// Description:  The converter's contract without a GPU: golden output,
//               determinism, error cases, warnings, assets and the writer.
//
// Dependencies: anyhow, serde_json; strobe-shadertoy; strobe-scene
// ============================================================================

//! Converter tests that need no GL context.
//!
//! The golden files under `tests/golden/` are the exact bytes the
//! converter produced when they were last reviewed. After an intended
//! change, run with `STROBE_UPDATE_GOLDEN=1` to rewrite them and read the
//! diff before committing.

use anyhow::{Context as _, Result, anyhow};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use strobe_shadertoy::convert::{ConvertError, Warning, write};
use strobe_shadertoy::{Converted, Options, Shader, convert};

const FIXTURES: [&str; 11] = [
    "single_image",
    "common_image",
    "buffer_feedback",
    "chain_four_buffers",
    "gl_traps",
    "legacy",
    "music",
    "missing_texture",
    "name_collisions",
    "cube_map",
    "keyboard",
];

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(name: &str) -> Result<String> {
    let path = manifest()
        .join("tests/fixtures")
        .join(format!("{name}.json"));
    std::fs::read_to_string(&path).with_context(|| path.display().to_string())
}

fn import(name: &str) -> Result<Converted> {
    let shader = Shader::from_json(&fixture(name)?)?;
    Ok(convert(&shader, &Options::default())?)
}

fn text<'a>(converted: &'a Converted, file: &str) -> Result<&'a str> {
    let bytes = converted
        .files
        .get(file)
        .ok_or_else(|| anyhow!("no file {file}; have {:?}", converted.files.keys()))?;
    Ok(std::str::from_utf8(bytes)?)
}

/// A shader built in the test: `passes` are `renderpass` entries.
fn shader(passes: Value) -> Result<Shader> {
    Ok(Shader::from_value(json!({
        "info": { "id": "Tst200", "name": "t", "username": "u" },
        "renderpass": passes
    }))?)
}

fn pass(kind: &str, name: &str, code: &str, inputs: Value) -> Value {
    json!({ "type": kind, "name": name, "code": code, "inputs": inputs, "outputs": [] })
}

const MAIN: &str = "void mainImage(out vec4 c, in vec2 p) { c = vec4(1.0); }";

fn image(code: &str) -> Value {
    pass("image", "Image", code, json!([]))
}

fn error_of(shader: &Shader) -> String {
    convert(shader, &Options::default())
        .err()
        .map(|e| e.to_string())
        .unwrap_or_else(|| "(converted without error)".to_string())
}

#[test]
fn golden_output_is_unchanged() -> Result<()> {
    let golden = manifest().join("tests/golden");
    let update = std::env::var_os("STROBE_UPDATE_GOLDEN").is_some();
    for (fixture_name, file) in [
        ("single_image", "scene.json"),
        ("single_image", "main.glsl"),
        ("chain_four_buffers", "scene.json"),
        ("chain_four_buffers", "passes/st_clock.glsl"),
        ("chain_four_buffers", "passes/buffer_c.glsl"),
        ("common_image", "main.glsl"),
        ("legacy", "main.glsl"),
        ("music", "main.glsl"),
    ] {
        let converted = import(fixture_name)?;
        let actual = text(&converted, file)?;
        let path = golden.join(fixture_name).join(file);
        if update {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, actual)?;
        }
        let expected = std::fs::read_to_string(&path)
            .with_context(|| format!("{} (STROBE_UPDATE_GOLDEN=1 writes it)", path.display()))?;
        assert_eq!(
            actual, expected,
            "{fixture_name}/{file} differs from its golden file"
        );
    }
    Ok(())
}

#[test]
fn the_same_input_gives_byte_identical_output() -> Result<()> {
    for name in FIXTURES {
        let (first, second) = (import(name)?, import(name)?);
        assert_eq!(first, second, "{name}: two conversions differ");
        // The writer adds nothing of its own either.
        let library = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("determinism");
        let a = write(&first, &library.join("a"), true)?;
        let b = write(&second, &library.join("b"), true)?;
        for file in first.files.keys() {
            assert_eq!(
                std::fs::read(a.join(file))?,
                std::fs::read(b.join(file))?,
                "{name}/{file} differs on disk"
            );
        }
    }
    Ok(())
}

#[test]
fn every_fixture_makes_a_valid_scene_whose_files_exist() -> Result<()> {
    for name in FIXTURES {
        let converted = import(name)?;
        let json = text(&converted, "scene.json")?;
        let def = strobe_scene::SceneDef::parse(json, "t")?;
        let sources = def
            .pass_sources
            .as_ref()
            .ok_or_else(|| anyhow!("{name}: no PASS_SOURCES"))?;
        assert_eq!(sources.len(), def.passes.len(), "{name}: one file per pass");
        for file in sources {
            assert!(converted.files.contains_key(file), "{name}: {file} missing");
        }
        for image in &def.images {
            assert!(
                converted.files.contains_key(&image.path),
                "{name}: {} missing",
                image.path
            );
        }
        assert!(
            converted.files.contains_key("main.glsl"),
            "{name}: main.glsl"
        );
        assert_eq!(
            sources.last().map(String::as_str),
            Some("main.glsl"),
            "{name}: the Image pass is last"
        );
    }
    Ok(())
}

#[test]
fn the_five_strobe_controls_are_always_added_in_their_group() -> Result<()> {
    // A shader that does not read iMouse, which adds two more (I-14).
    let converted = import("common_image")?;
    let def = strobe_scene::SceneDef::parse(text(&converted, "scene.json")?, "t")?;
    let names: Vec<&str> = def.controls.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "st_speed",
            "st_audio_time",
            "st_bass_flash",
            "st_zoom",
            "st_hue"
        ],
        "the PLAN 6.3 controls, prefixed"
    );
    let json: Value = serde_json::from_str(text(&converted, "scene.json")?)?;
    let groups: Vec<&str> = json["CONTROLS"]
        .as_array()
        .ok_or_else(|| anyhow!("no CONTROLS"))?
        .iter()
        .filter_map(|c| c["UI_GROUP"].as_str())
        .collect();
    assert_eq!(groups, vec!["Strobe"; 5], "all in the Strobe group");
    Ok(())
}

#[test]
fn a_shader_that_reads_imouse_gets_a_mouse_pad_and_a_click_toggle() -> Result<()> {
    let converted = import("single_image")?;
    let json: Value = serde_json::from_str(text(&converted, "scene.json")?)?;
    let controls = json["CONTROLS"]
        .as_array()
        .ok_or_else(|| anyhow!("no CONTROLS"))?;
    let kinds: Vec<(&str, &str)> = controls
        .iter()
        .filter_map(|c| Some((c["NAME"].as_str()?, c["TYPE"].as_str()?)))
        .collect();
    assert_eq!(
        kinds[5..],
        [("st_mouse_pad", "xy"), ("st_mouse_click", "toggle")],
        "after the five, in their group: {kinds:?}"
    );
    assert!(
        controls
            .iter()
            .all(|c| c["UI_GROUP"].as_str() == Some("Strobe")),
        "all in the Strobe group"
    );
    strobe_scene::SceneDef::parse(text(&converted, "scene.json")?, "t")?;
    Ok(())
}

/// What `scene.json` says about each buffer pass, by target name.
fn buffer_flags(converted: &Converted) -> Result<Vec<(String, bool, bool)>> {
    let json: Value = serde_json::from_str(text(converted, "scene.json")?)?;
    Ok(json["PASSES"]
        .as_array()
        .ok_or_else(|| anyhow!("no PASSES"))?
        .iter()
        .filter_map(|p| Some((p["TARGET"].as_str()?.to_string(), p)))
        .filter(|(target, _)| target.starts_with("st_buf_"))
        .map(|(target, p)| {
            (
                target,
                p["FULL_PRECISION"].as_bool().unwrap_or(false),
                p["DOUBLE_BUFFER"].as_bool().unwrap_or(false),
            )
        })
        .collect())
}

#[test]
fn only_a_buffer_that_is_read_at_or_before_itself_gets_two_targets_and_32_bit_floats() -> Result<()>
{
    // Buffer A reads itself; B is read only by the Image pass after it.
    let buffer = |name: &str, id: u32, code: &str, inputs: Value| {
        json!({ "type": "buffer", "name": name, "code": code, "inputs": inputs,
                "outputs": [{ "id": id, "channel": 0 }] })
    };
    let from = |id: u32, channel: u32| {
        json!({ "channel": channel, "ctype": "buffer", "id": id,
                "src": "/media/previz/buffer00.png" })
    };
    let shader = shader(json!([
        buffer(
            "Buffer A",
            257,
            "void mainImage(out vec4 c, in vec2 p) { c = texelFetch(iChannel0, ivec2(p), 0) + 0.001; }",
            json!([from(257, 0)])
        ),
        buffer("Buffer B", 258, MAIN, json!([])),
        pass(
            "image",
            "Image",
            "void mainImage(out vec4 c, in vec2 p) { c = texelFetch(iChannel0, ivec2(p), 0) + texelFetch(iChannel1, ivec2(p), 0); }",
            json!([from(257, 0), from(258, 1)])
        ),
    ]))?;
    let flags = buffer_flags(&convert(&shader, &Options::default())?)?;
    assert_eq!(flags.len(), 2, "two buffers: {flags:?}");
    assert!(flags[0].1 && flags[0].2, "A feeds back: {flags:?}");
    assert_eq!(
        (flags[1].1, flags[1].2),
        (false, false),
        "B is read only later: one half-float target: {flags:?}"
    );
    // The Import precision setting keeps the second target and drops 32 bits.
    let slow = convert(
        &shader,
        &Options {
            half_precision_buffers: true,
            ..Options::default()
        },
    )?;
    let flags = buffer_flags(&slow)?;
    assert_eq!(
        (flags[0].1, flags[0].2),
        (false, true),
        "half precision still doubles A: {flags:?}"
    );
    Ok(())
}

#[test]
fn the_four_buffer_chain_marks_only_the_buffer_an_earlier_pass_reads() -> Result<()> {
    let flags = buffer_flags(&import("chain_four_buffers")?)?;
    let marked: Vec<&str> = flags
        .iter()
        .filter(|(_, full, double)| *full && *double)
        .map(|(target, _, _)| target.as_str())
        .collect();
    assert_eq!(marked.len(), 1, "only D, which C reads first: {flags:?}");
    assert!(
        flags.iter().all(|(_, full, double)| full == double),
        "FULL_PRECISION and DOUBLE_BUFFER go together: {flags:?}"
    );
    Ok(())
}

#[test]
fn the_source_block_keeps_provenance_and_the_tab_line_map() -> Result<()> {
    let converted = import("common_image")?;
    let json: Value = serde_json::from_str(text(&converted, "scene.json")?)?;
    let source = &json["SOURCE"];
    assert_eq!(source["kind"], "shadertoy", "kind");
    assert_eq!(source["id"], "Tst002", "id");
    assert_eq!(
        source["url"], "https://www.shadertoy.com/view/Tst002",
        "url"
    );
    assert_eq!(source["author"], "strobe-tests", "author");
    assert_eq!(source["name"], "Common and image", "name");
    let note = source["license_note"].as_str().unwrap_or_default();
    assert!(
        note.contains("CC BY-NC-SA") && note.contains("commercial"),
        "licence note: {note}"
    );

    // code_line really is where the pass tab's line 1 sits in the file.
    let main = text(&converted, "main.glsl")?;
    let lines: Vec<&str> = main.lines().collect();
    let entry = &source["passes"][0];
    let code_line = entry["code_line"].as_u64().unwrap_or(0) as usize;
    let common_line = entry["common_line"].as_u64().unwrap_or(0) as usize;
    assert!(
        lines
            .get(code_line - 1)
            .is_some_and(|l| l.starts_with("void mainImage")),
        "line {code_line} should open the Image tab, got {:?}",
        lines.get(code_line - 1)
    );
    assert!(
        lines
            .get(common_line - 1)
            .is_some_and(|l| l.starts_with("const float PI")),
        "line {common_line} should open the Common tab, got {:?}",
        lines.get(common_line - 1)
    );
    Ok(())
}

#[test]
fn only_the_names_a_pass_uses_are_in_its_shim() -> Result<()> {
    let converted = import("single_image")?;
    let main = text(&converted, "main.glsl")?;
    for used in ["iResolution", "iTime", "iMouse"] {
        assert!(
            main.contains(&format!("#define {used} strobe_{used}")),
            "{used} defined"
        );
    }
    for unused in [
        "iDate",
        "iFrame",
        "iChannel0",
        "iSampleRate",
        "iChannelResolution",
    ] {
        assert!(
            !main.contains(&format!("#define {unused}")),
            "{unused} not defined"
        );
    }
    // A shader that never reads time gets no clock pass at all.
    let converted = convert(&shader(json!([image(MAIN)]))?, &Options::default())?;
    assert!(
        !converted.files.contains_key("passes/st_clock.glsl"),
        "no clock file"
    );
    let json: Value = serde_json::from_str(text(&converted, "scene.json")?)?;
    assert_eq!(json["PASSES"], json!([]), "and no listed passes");
    Ok(())
}

#[test]
fn a_main_vr_runs_in_a_headset_and_main_image_everywhere_else() -> Result<()> {
    let code = format!(
        "{MAIN}\nvoid mainVR(out vec4 c, in vec2 p, in vec3 ro, in vec3 rd) {{ c = vec4(rd, 1.0); }}\n"
    );
    let converted = convert(&shader(json!([image(&code)]))?, &Options::default())?;
    let main = text(&converted, "main.glsl")?;
    assert!(
        main.contains("if (strobe_VrActive())")
            && main.contains(
                "mainVR(strobe_color, strobe_fragCoord, strobe_VrOrigin(), strobe_VrDir());"
            )
            && main.contains("mainImage(strobe_color, strobe_fragCoord);"),
        "both entry points, chosen by the headset (D761):\n{main}"
    );
    assert!(
        strobe_gfx::vr::asks_for_rays(main),
        "so immersive mode draws it per eye"
    );
    let plain = convert(&shader(json!([image(MAIN)]))?, &Options::default())?;
    assert!(
        !text(&plain, "main.glsl")?.contains("strobe_VrActive"),
        "a shader without mainVR keeps the plain entry point"
    );
    Ok(())
}

#[test]
fn twenty_thousand_chained_defines_convert_in_under_a_second() -> Result<()> {
    let mut code = String::from("#define M0 iSampleRate\n");
    for n in 1..20_000 {
        code.push_str(&format!("#define M{n} (M{} + 1.0)\n", n - 1));
    }
    code.push_str(
        "const float K = M19999;\n\
         void mainImage(out vec4 c, in vec2 p) { c = vec4(K / 48000.0); }",
    );
    let started = std::time::Instant::now();
    let converted = convert(&shader(json!([image(&code)]))?, &Options::default())?;
    let took = started.elapsed();
    assert!(
        took < std::time::Duration::from_secs(1),
        "converted in {took:?}"
    );
    assert!(
        text(&converted, "main.glsl")?.contains("#define iSampleRate 44100.0"),
        "the const reaches iSampleRate through the whole chain"
    );
    Ok(())
}

#[test]
fn i_sample_rate_reads_the_hosts_rate_except_in_a_const() -> Result<()> {
    let reads = "void mainImage(out vec4 c, in vec2 p) { c = vec4(iSampleRate / 96000.0); }";
    let converted = convert(&shader(json!([image(reads)]))?, &Options::default())?;
    let main = text(&converted, "main.glsl")?;
    assert!(
        main.contains("strobe_SampleRate > 0.0 ? strobe_SampleRate : 44100.0"),
        "the analyser's rate, 44100 without one (I-09)"
    );
    let in_const = "const float NYQUIST = iSampleRate * 0.5;
                    void mainImage(out vec4 c, in vec2 p) { c = vec4(NYQUIST / 48000.0); }";
    let converted = convert(&shader(json!([image(in_const)]))?, &Options::default())?;
    let main = text(&converted, "main.glsl")?;
    assert!(
        main.contains("#define iSampleRate 44100.0") && !main.contains("strobe_SampleRate >"),
        "a const initialiser needs a constant expression, so it keeps the literal"
    );
    // Through the author's macros, two deep and one of them in Common: the
    // const still reads the uniform once the macros expand.
    let through_macro = "#define NYQ (RATE * 0.5)
                         const float NYQUIST = NYQ;
                         void mainImage(out vec4 c, in vec2 p) { c = vec4(NYQUIST / 48000.0); }";
    let common = "#define RATE \\\n    iSampleRate\n";
    let converted = convert(
        &shader(json!([
            pass("common", "Common", common, json!([])),
            image(through_macro)
        ]))?,
        &Options::default(),
    )?;
    let main = text(&converted, "main.glsl")?;
    assert!(
        main.contains("#define iSampleRate 44100.0") && !main.contains("strobe_SampleRate >"),
        "a const that reaches iSampleRate through macros keeps the literal"
    );
    // A macro that names it beside an unrelated const is not a const read.
    let beside = "#define RATE iSampleRate
                  const float K = 0.5;
                  void mainImage(out vec4 c, in vec2 p) { c = vec4(K * RATE / 96000.0); }";
    let converted = convert(&shader(json!([image(beside)]))?, &Options::default())?;
    let main = text(&converted, "main.glsl")?;
    assert!(
        main.contains("strobe_SampleRate > 0.0 ? strobe_SampleRate : 44100.0"),
        "a const beside a macro that reads the rate keeps the host's rate"
    );
    Ok(())
}

#[test]
fn author_declarations_of_assembler_names_are_aliased_away() -> Result<()> {
    let converted = import("common_image")?;
    let main = text(&converted, "main.glsl")?;
    assert!(
        main.contains("#define PI strobe_user_PI"),
        "const float PI is renamed"
    );
    // A shader that #defines PI itself needs no alias.
    let code = format!("#define PI 3.14159\n{MAIN}\nfloat f() {{ return PI; }}");
    let converted = convert(&shader(json!([image(&code)]))?, &Options::default())?;
    assert!(
        !text(&converted, "main.glsl")?.contains("strobe_user_PI"),
        "a macro PI is left alone"
    );
    Ok(())
}

#[test]
fn legacy_source_is_normalised_and_reported() -> Result<()> {
    let converted = import("legacy")?;
    let buffer = text(&converted, "passes/buffer_a.glsl")?;
    let image = text(&converted, "main.glsl")?;
    assert!(
        !buffer.contains("precision") && !buffer.contains("#extension"),
        "stripped"
    );
    assert!(
        !buffer.contains("uniform vec3 iResolution"),
        "redeclaration removed"
    );
    assert!(
        image.contains("texture(iChannel0") || image.contains("texture(st_buf_a"),
        "texture2D renamed"
    );
    assert!(
        image.contains("strobe_gl_FragColor = texture"),
        "gl_FragColor renamed"
    );
    assert!(
        image.contains(
            "return strobe_end(strobe_gl_FragColor.x == -65504.0 ? strobe_color : strobe_gl_FragColor)"
        ),
        "and returned once written"
    );
    assert!(
        buffer.contains("#ifdef GL_ES\n#define tanh strobe_user_tanh\n#endif"),
        "a user tanh is aliased for ES"
    );
    assert!(
        converted
            .rewrites
            .iter()
            .any(|(pass, _)| pass == "Buffer A"),
        "rewrites are reported by pass: {:?}",
        converted.rewrites
    );
    Ok(())
}

#[test]
fn unsupported_things_are_errors_that_name_the_pass_and_channel() -> Result<()> {
    let cases = [
        (
            json!([
                image(MAIN),
                pass(
                    "sound",
                    "Sound",
                    "vec2 mainSound(int s, float t){return vec2(0.);}",
                    json!([])
                )
            ]),
            "Sound",
        ),
        (
            json!([image(MAIN), pass("cubemap", "Cube A", MAIN, json!([]))]),
            "Cubemap pass",
        ),
        (
            json!([pass(
                "image",
                "Image",
                MAIN,
                json!([{ "id": "4dX3Rr", "channel": 2, "ctype": "cubemap",
                         "src": "/media/previz/cubemap00.png" }])
            )]),
            "cubemap input reading Cube A on channel 2",
        ),
        (
            json!([pass(
                "image",
                "Image",
                MAIN,
                json!([{ "channel": 1, "ctype": "volume", "src": "/media/a/x.bin" }])
            )]),
            "volume input on channel 1",
        ),
        (json!([pass("hologram", "H", MAIN, json!([]))]), "hologram"),
    ];
    for (passes, needle) in cases {
        let message = error_of(&shader(passes)?);
        assert!(
            message.contains(needle) && message.contains("not supported"),
            "{needle}: {message}"
        );
    }
    Ok(())
}

#[test]
fn structural_mistakes_have_specific_errors() -> Result<()> {
    let image_with = |inputs: Value| pass("image", "Image", MAIN, inputs);
    let checks = [
        (
            json!([pass("common", "Common", "", json!([]))]),
            "no Image pass",
        ),
        (json!([image(MAIN), image(MAIN)]), "2 Image passes"),
        (json!([image("void notMain() {}")]), "no `mainImage`"),
        (
            json!([image_with(
                json!([{ "channel": 4, "ctype": "texture", "src": "/a.png" }])
            )]),
            "channels 0 to 3",
        ),
        (
            json!([image_with(json!([
                { "channel": 0, "ctype": "keyboard" }, { "channel": 0, "ctype": "keyboard" }
            ]))]),
            "two inputs on channel 0",
        ),
        (
            json!([image_with(
                json!([{ "id": 999, "channel": 0, "ctype": "buffer" }])
            )]),
            "matches no buffer pass",
        ),
        (
            json!([image_with(json!([{ "channel": 0, "ctype": "texture" }]))]),
            "no `src` or `filepath`",
        ),
        (
            json!([image(
                "float st_zoom = 1.0;\nvoid mainImage(out vec4 c, in vec2 p){c=vec4(st_zoom);}"
            )]),
            "reserves",
        ),
    ];
    for (passes, needle) in checks {
        let message = error_of(&shader(passes)?);
        assert!(
            message.contains(needle),
            "expected `{needle}`, got: {message}"
        );
    }
    let five: Vec<Value> = (0..5)
        .map(|i| pass("buffer", &format!("Buffer {i}"), MAIN, json!([])))
        .chain([image(MAIN)])
        .collect();
    assert!(
        error_of(&shader(Value::Array(five))?).contains("only A to D"),
        "five buffers"
    );
    Ok(())
}

#[test]
fn inputs_with_no_live_equivalent_read_black_with_a_warning() -> Result<()> {
    let inputs = json!([
        { "channel": 0, "ctype": "video", "src": "/media/a/v.webm" },
        { "channel": 1, "ctype": "webcam" },
        { "channel": 2, "ctype": "keyboard" },
    ]);
    let code = "void mainImage(out vec4 c, in vec2 p) { c = texture(iChannel0, p) + texture(iChannel1, p) + texture(iChannel2, p); }";
    let converted = convert(
        &shader(json!([pass("image", "Image", code, inputs)]))?,
        &Options::default(),
    )?;
    let kinds: Vec<&str> = converted
        .warnings
        .iter()
        .filter_map(|w| {
            if let Warning::InputBoundToBlack { kind, .. } = w {
                Some(kind.as_str())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        kinds,
        vec!["video", "webcam", "keyboard"],
        "one warning each"
    );
    assert!(
        converted.files.contains_key("images/st_black.png"),
        "the black image is shipped"
    );
    let main = text(&converted, "main.glsl")?;
    assert!(
        main.contains("#define iChannel1 st_black"),
        "bound to black: {main}"
    );
    assert!(
        main.contains("#define iChannel2 st_keyboard"),
        "the keyboard reads its own image: {main}"
    );
    Ok(())
}

#[test]
fn a_keyboard_input_reads_a_256_by_3_image_with_every_key_up() -> Result<()> {
    let converted = import("keyboard")?;
    let def = strobe_scene::SceneDef::parse(text(&converted, "scene.json")?, "t")?;
    let keyboard = def
        .images
        .iter()
        .find(|i| i.name == "st_keyboard")
        .ok_or_else(|| anyhow!("no st_keyboard image: {:?}", def.images))?;
    assert_eq!(
        (
            keyboard.path.as_str(),
            keyboard.filter,
            keyboard.wrap,
            keyboard.vflip
        ),
        (
            "images/st_keyboard.png",
            strobe_scene::scene::Filter::Nearest,
            strobe_scene::scene::Wrap::Clamp,
            false
        ),
        "nearest and clamped, as Shadertoy creates it, and not flipped"
    );
    let png = converted
        .files
        .get("images/st_keyboard.png")
        .ok_or_else(|| anyhow!("the keyboard picture is shipped"))?;
    let picture = image::load_from_memory(png)?.into_luma8();
    assert_eq!(picture.dimensions(), (256, 3), "Shadertoy's layout");
    assert!(
        picture.pixels().all(|p| p.0 == [0]),
        "every key up, in all three rows"
    );
    let main = text(&converted, "main.glsl")?;
    assert!(
        main.contains("#define iChannel1 st_keyboard"),
        "channel 1 is the keyboard: {main}"
    );
    assert!(
        converted
            .warnings
            .iter()
            .any(|w| w.to_string().contains("every key reads as up")),
        "the import says no key arrives: {:?}",
        converted.warnings
    );
    Ok(())
}

/// The face file names of `cube_map.json`'s cube, in Shadertoy's order.
fn cube_faces() -> [String; 6] {
    let stem = "c0ffee00".repeat(8);
    std::array::from_fn(|face| match face {
        0 => format!("{stem}.png"),
        n => format!("{stem}_{n}.png"),
    })
}

#[test]
fn a_cube_map_with_its_six_faces_becomes_a_scene_cube_map() -> Result<()> {
    let shader = Shader::from_json(&fixture("cube_map")?)?;
    let mut options = Options::default();
    for (n, file) in cube_faces().iter().enumerate() {
        options.assets.insert(file.clone(), vec![n as u8; 3]);
    }
    let converted = convert(&shader, &options)?;
    assert!(converted.pending_assets.is_empty(), "nothing pending");
    assert!(converted.warnings.is_empty(), "{:?}", converted.warnings);
    for (n, file) in cube_faces().iter().enumerate() {
        assert_eq!(
            converted.files.get(&format!("images/{file}")),
            Some(&vec![n as u8; 3]),
            "face {n} is copied in"
        );
    }
    let def = strobe_scene::SceneDef::parse(text(&converted, "scene.json")?, "t")?;
    let [cube] = def.cubemaps.as_slice() else {
        return Err(anyhow!("one cube map: {:?}", def.cubemaps));
    };
    assert_eq!(cube.name, "st_cube0", "its sampler");
    let expected: Vec<String> = cube_faces().iter().map(|f| format!("images/{f}")).collect();
    assert_eq!(cube.paths, expected, "+X, -X, +Y, -Y, +Z, -Z: _1 to _5");
    assert!(!cube.vflip, "the fixture's sampler says vflip false");
    let main = text(&converted, "main.glsl")?;
    assert!(
        main.contains("#define iChannel0 st_cube0"),
        "iChannel0 is the samplerCube: {main}"
    );
    assert!(
        !converted.files.contains_key("images/st_black.png"),
        "nothing black"
    );

    // `vflip` on the sampler travels to the cube, which flips as Shadertoy does.
    let mut value: Value = serde_json::from_str(&fixture("cube_map")?)?;
    value["renderpass"][0]["inputs"][0]["sampler"]["vflip"] = json!("true");
    value["renderpass"][0]["inputs"][0]["sampler"]["filter"] = json!("linear");
    let flipped = convert(&Shader::from_value(value)?, &options)?;
    let def = strobe_scene::SceneDef::parse(text(&flipped, "scene.json")?, "t")?;
    assert!(
        def.cubemaps.first().is_some_and(|c| c.vflip),
        "VFLIP is written: {:?}",
        def.cubemaps
    );
    assert!(
        flipped
            .warnings
            .iter()
            .any(|w| matches!(w, Warning::CubeFilterIgnored { filter, .. } if filter == "linear")),
        "a filter the cube cannot honour is a warning: {:?}",
        flipped.warnings
    );
    Ok(())
}

#[test]
fn a_cube_map_missing_a_face_reads_a_black_cube_and_lists_every_missing_face() -> Result<()> {
    let shader = Shader::from_json(&fixture("cube_map")?)?;
    let mut options = Options::default();
    // Faces 0 and 1 are here; 2 to 5 are not.
    for file in cube_faces().iter().take(2) {
        options.assets.insert(file.clone(), vec![7]);
    }
    let converted = convert(&shader, &options)?;
    let pending: Vec<&str> = converted
        .pending_assets
        .iter()
        .map(|a| a.file.as_str())
        .collect();
    let faces = cube_faces();
    let missing: Vec<&str> = faces.iter().skip(2).map(String::as_str).collect();
    assert_eq!(pending, missing, "the four missing faces are pending");
    assert!(
        converted.pending_assets.iter().all(|a| a
            .url
            .starts_with("https://www.shadertoy.com/media/a/c0ffee00")),
        "with their URLs: {:?}",
        converted.pending_assets
    );
    let def = strobe_scene::SceneDef::parse(text(&converted, "scene.json")?, "t")?;
    let [cube] = def.cubemaps.as_slice() else {
        return Err(anyhow!("one cube map: {:?}", def.cubemaps));
    };
    assert_eq!(cube.name, "st_black_cube", "the black cube");
    assert_eq!(
        cube.paths,
        vec!["images/st_black.png".to_string(); 6],
        "six square black faces"
    );
    assert!(
        converted.files.contains_key("images/st_black.png"),
        "the black picture is shipped"
    );
    assert!(
        text(&converted, "main.glsl")?.contains("#define iChannel0 st_black_cube"),
        "iChannel0 is the black cube"
    );

    let strict = convert(
        &shader,
        &Options {
            strict_assets: true,
            ..options
        },
    );
    assert!(
        matches!(&strict, Err(ConvertError::MissingAsset(a)) if a.file == cube_faces()[2]),
        "strict mode names the first missing face: {strict:?}"
    );
    Ok(())
}

#[test]
fn reading_an_unconnected_channel_warns() -> Result<()> {
    let code = "void mainImage(out vec4 c, in vec2 p) { c = texture(iChannel3, p); }";
    let converted = convert(&shader(json!([image(code)]))?, &Options::default())?;
    assert!(
        converted
            .warnings
            .iter()
            .any(|w| matches!(w, Warning::UnboundChannelRead { channel: 3, .. })),
        "{:?}",
        converted.warnings
    );
    Ok(())
}

#[test]
fn a_missing_texture_is_a_warning_with_its_url_or_an_error_when_strict() -> Result<()> {
    let shader = Shader::from_json(&fixture("missing_texture")?)?;
    let converted = convert(&shader, &Options::default())?;
    let message = converted
        .warnings
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        message.contains("0123456789abcdef")
            && message.contains("https://www.shadertoy.com/media/a/")
            && message.contains("reads black"),
        "the warning says which file, from where, and what happens: {message}"
    );
    let pending = text(&converted, "images/pending-assets.json")?;
    let list: Value = serde_json::from_str(pending)?;
    assert_eq!(list[0]["pass"], "Image", "pass");
    assert_eq!(list[0]["channel"], 0, "channel");
    assert!(
        list[0]["file"]
            .as_str()
            .unwrap_or("")
            .starts_with("images/0123"),
        "file"
    );

    let strict = convert(
        &shader,
        &Options {
            strict_assets: true,
            ..Options::default()
        },
    );
    assert!(
        matches!(&strict, Err(ConvertError::MissingAsset(a)) if a.channel == 0),
        "strict mode refuses: {strict:?}"
    );
    Ok(())
}

#[test]
fn a_supplied_texture_is_copied_in_with_its_sampler_settings() -> Result<()> {
    let name = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.jpg";
    let mut value: Value = serde_json::from_str(&fixture("missing_texture")?)?;
    value["renderpass"][0]["inputs"][0]["sampler"] = json!({
        "filter": "nearest", "wrap": "clamp", "vflip": "false", "srgb": "true", "internal": "byte"
    });
    let shader = Shader::from_value(value)?;
    let mut options = Options::default();
    options.assets.insert(name.to_string(), vec![1, 2, 3]);
    let converted = convert(&shader, &options)?;
    assert_eq!(
        converted.files.get(&format!("images/{name}")),
        Some(&vec![1, 2, 3]),
        "copied"
    );
    assert!(converted.pending_assets.is_empty(), "nothing pending");
    let def = strobe_scene::SceneDef::parse(text(&converted, "scene.json")?, "t")?;
    let image = &def.images[0];
    assert_eq!(image.path, format!("images/{name}"), "path");
    assert_eq!(
        (image.filter, image.wrap, image.vflip),
        (
            strobe_scene::scene::Filter::Nearest,
            strobe_scene::scene::Wrap::Clamp,
            false
        ),
        "filter, wrap and vflip survive"
    );
    assert!(
        converted
            .warnings
            .iter()
            .any(|w| matches!(w, Warning::SrgbNotDecoded { .. })),
        "sRGB is not decoded, and the import says so: {:?}",
        converted.warnings
    );
    assert!(
        !converted.files.contains_key("images/st_black.png"),
        "no black needed"
    );
    Ok(())
}

#[test]
fn texture_file_names_never_collide_with_generated_files_or_each_other() -> Result<()> {
    // A texture named like the black placeholder or the pending list was
    // written over by it (or over it), and two URLs ending in the same
    // name shared one file, so one channel showed the other's picture.
    let code = "void mainImage(out vec4 c, in vec2 p) { c = texture(iChannel0, p) + \
                texture(iChannel1, p) + texture(iChannel2, p) + texture(iChannel3, p); }";
    let urls = [
        "/media/a/st_black.png",
        "https://x.test/pending-assets.json",
        "/media/a/x.png",
        "https://x.test/b/X.png",
    ];
    let inputs: Vec<Value> = urls
        .iter()
        .enumerate()
        .map(|(channel, src)| json!({ "channel": channel, "ctype": "texture", "src": src }))
        .collect();
    let shader = shader(json!([pass("image", "Image", code, json!(inputs))]))?;
    let first = convert(&shader, &Options::default())?;
    let mut names: Vec<String> = first
        .pending_assets
        .iter()
        .map(|asset| asset.file.to_ascii_lowercase())
        .collect();
    names.sort();
    names.dedup();
    assert_eq!(
        names.len(),
        4,
        "four files, case aside: {:?}",
        first.pending_assets
    );
    assert!(
        names
            .iter()
            .all(|name| name != "st_black.png" && name != "pending-assets.json"),
        "none is a generated file: {names:?}"
    );
    // Supply the first three, each by the name the pending list gave it,
    // with bytes of its own; the fourth stays missing, so the black
    // placeholder and the pending list are written beside them.
    let mut options = Options::default();
    for (index, asset) in first.pending_assets.iter().enumerate().take(3) {
        options
            .assets
            .insert(asset.file.clone(), vec![index as u8 + 1; 4]);
    }
    let converted = convert(&shader, &options)?;
    for index in 0..3_u8 {
        let bytes = vec![index + 1; 4];
        assert_eq!(
            converted
                .files
                .values()
                .filter(|file| **file == bytes)
                .count(),
            1,
            "texture {index} is one file of its own"
        );
    }
    let black = converted
        .files
        .get("images/st_black.png")
        .ok_or_else(|| anyhow!("no black placeholder"))?;
    assert!(black.starts_with(b"\x89PNG"), "the placeholder is intact");
    let pending: Value = serde_json::from_str(text(&converted, "images/pending-assets.json")?)?;
    assert!(
        pending.to_string().contains("X.png"),
        "the pending list is intact and names the missing one: {pending}"
    );
    Ok(())
}

#[test]
fn the_original_json_can_travel_with_the_scene() -> Result<()> {
    let shader = Shader::from_json(&fixture("single_image")?)?;
    let original = fixture("single_image")?;
    let converted = convert(
        &shader,
        &Options {
            original_json: Some(original.clone()),
            name: Some("My title".to_string()),
            ..Options::default()
        },
    )?;
    assert_eq!(text(&converted, "shadertoy.json")?, original, "verbatim");
    assert_eq!(converted.title, "My title", "--name wins");
    assert_eq!(
        converted.folder_name, "my-title-Tst001.synScene",
        "and names the folder"
    );
    Ok(())
}

#[test]
fn the_writer_is_atomic_and_refuses_to_clobber() -> Result<()> {
    let converted = import("chain_four_buffers")?;
    let library = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("writer");
    let _ = std::fs::remove_dir_all(&library);

    let dir = write(&converted, &library, false)?;
    assert!(
        dir.join("main.glsl").is_file() && dir.join("scene.json").is_file(),
        "written"
    );
    let leftovers: Vec<String> = std::fs::read_dir(&library)?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        leftovers,
        vec![converted.folder_name.clone()],
        "no staging folder left behind"
    );
    assert_eq!(
        strobe_scene::load::scan(&library)?,
        vec![dir.clone()],
        "the scene library lists the new scene"
    );

    let again = write(&converted, &library, false);
    assert!(
        again
            .err()
            .is_some_and(|e| e.to_string().contains("already exists")),
        "a second import without --force is refused"
    );
    std::fs::write(dir.join("main.glsl"), "x")?;
    std::fs::write(dir.join("mine.glsl"), "x")?;
    std::fs::write(dir.join("mine.txt"), "x")?;
    write(&converted, &library, true)?;
    assert_ne!(
        std::fs::read_to_string(dir.join("main.glsl"))?,
        "x",
        "--force replaces the converter's own files"
    );
    assert!(
        dir.join("mine.txt").is_file() && dir.join("mine.glsl").is_file(),
        "--force keeps what the user added (D919, D1149)"
    );
    assert!(
        Path::new(&dir).join("passes/buffer_d.glsl").is_file(),
        "and the new one is complete"
    );
    let entries = std::fs::read_dir(&library)?.count();
    assert_eq!(entries, 1, "no .replaced or .importing leftovers");
    Ok(())
}

#[test]
fn buffer_order_comes_from_names_then_ids_then_position() -> Result<()> {
    let mk = |name: &str, id: Value| {
        json!({ "type": "buffer", "name": name, "code": MAIN, "inputs": [],
                "outputs": [{ "id": id, "channel": 0 }] })
    };
    // Names missing: output ids 258 and 257 decide.
    let by_id = convert(
        &shader(json!([image(MAIN), mk("", json!(258)), mk("", json!(257))]))?,
        &Options::default(),
    )?;
    let sources = text(&by_id, "scene.json")?;
    assert!(
        sources.find("passes/buffer_a.glsl") < sources.find("passes/buffer_b.glsl"),
        "A before B: {sources}"
    );
    // Nothing usable: listed order is A, B.
    let by_position = convert(
        &shader(json!([
            image(MAIN),
            mk("x", json!("p")),
            mk("y", json!("q"))
        ]))?,
        &Options::default(),
    )?;
    assert!(
        by_position.files.contains_key("passes/buffer_b.glsl"),
        "two buffers, A and B"
    );
    Ok(())
}

#[test]
fn two_channels_reading_one_buffer_with_different_wrap_each_get_their_own_sampler() -> Result<()> {
    let sampler = |wrap: &str| {
        json!({ "filter": "nearest", "wrap": wrap, "vflip": "true", "srgb": "false",
                "internal": "byte" })
    };
    let buffer = json!({ "type": "buffer", "name": "Buffer A",
        "code": "void mainImage(out vec4 c, in vec2 p) { c = vec4(p / iResolution.xy, 0.0, 1.0); }\n",
        "inputs": [], "outputs": [ { "id": 257, "channel": 0 } ] });
    let image = pass(
        "image",
        "Image",
        "void mainImage(out vec4 c, in vec2 p) { \
         c = texture(iChannel0, vec2(1.25, 0.5)) + texture(iChannel1, vec2(1.25, 0.5)); }\n",
        json!([
            { "id": 257, "ctype": "buffer", "channel": 0, "sampler": sampler("clamp") },
            { "id": 257, "ctype": "buffer", "channel": 1, "sampler": sampler("repeat") }
        ]),
    );
    let converted = convert(&shader(json!([buffer, image]))?, &Options::default())?;
    assert!(
        !converted
            .warnings
            .iter()
            .any(|w| matches!(w, Warning::SamplerConflict { .. })),
        "a second setting is honoured now, not warned about: {:?}",
        converted.warnings
    );
    let def = strobe_scene::SceneDef::parse(text(&converted, "scene.json")?, "t")?;
    let buffer_pass = def
        .passes
        .iter()
        .find(|p| p.target.as_deref() == Some("st_buf_a"))
        .ok_or_else(|| anyhow!("no Buffer A pass"))?;
    assert_eq!(
        buffer_pass.wrap,
        strobe_scene::scene::Wrap::Clamp,
        "the buffer keeps its first reader's wrap"
    );
    assert_eq!(buffer_pass.aliases.len(), 1, "the other wrap has a name");
    let alias = &buffer_pass.aliases[0];
    assert_eq!(
        alias.wrap,
        strobe_scene::scene::Wrap::Repeat,
        "the alias repeats"
    );
    let main = text(&converted, "main.glsl")?;
    assert!(
        main.contains(&alias.name) && main.contains("st_buf_a"),
        "iChannel0 reads the buffer and iChannel1 its alias: {main}"
    );
    Ok(())
}

// ============================================================================
// Module:       strobe_shadertoy::convert::names
// Description:  Every name and file path the converter generates, and the
//               scene folder's name.
//
// Dependencies: std only
// ============================================================================

//! Generated names.
//!
//! Everything the converter adds to a scene has a name that starts `st_`
//! (scene-level: controls, pass targets, images) or `strobe_` (inside GLSL
//! shim code), so it cannot collide with a Shadertoy author's identifiers
//! in practice, and the converter checks that it does not in fact
//! ([`super::ConvertError::NameClash`]).
//!
//! The control names are not the plain `speed`, `zoom` and `hue` of the
//! plan. They are uniforms declared at global scope, `zoom` and `speed`
//! are among the commonest identifiers in Shadertoy code, and a shader
//! with `const float zoom = 2.0;` would then fail to compile. The prefix
//! costs a slightly less pretty label and removes that whole class of
//! failure (D92).

/// Control: playback speed multiplier for `iTime`.
pub(super) const SPEED: &str = "st_speed";
/// Control: how much `iTime`'s pace follows the bass.
pub(super) const AUDIO_TIME: &str = "st_audio_time";
/// Control: brightness kick on bass hits.
pub(super) const BASS_FLASH: &str = "st_bass_flash";
/// Control: zoom of the Image pass.
pub(super) const ZOOM: &str = "st_zoom";
/// Control: hue rotation of the Image pass, degrees.
pub(super) const HUE: &str = "st_hue";

/// Control: where a mouse press lands, 0 to 1 across the picture (I-14).
pub(super) const MOUSE_PAD: &str = "st_mouse_pad";
/// Control: the mouse button held down at the pad's position (I-14).
pub(super) const MOUSE_CLICK: &str = "st_mouse_click";

/// The group the five controls sit in.
pub(super) const CONTROL_GROUP: &str = "Strobe";

/// Pass target of the clock pass.
pub(super) const CLOCK_TARGET: &str = "st_clock";
/// Pass target of the frame pass, the frame `iFrame` counts from (D495).
pub(super) const FRAME_TARGET: &str = "st_frame";
/// Where the clock and frame passes' code lives: one file, two passes.
pub(super) const CLOCK_FILE: &str = "passes/st_clock.glsl";
/// The black image's sampler name.
pub(super) const BLACK_IMAGE: &str = "st_black";
/// Where the black image lives.
pub(super) const BLACK_FILE: &str = "images/st_black.png";
/// The pending list's file name under `images/` (D95).
pub(super) const PENDING_FILE_NAME: &str = "pending-assets.json";
/// The standard sampler the player provides for audio inputs.
pub(super) const AUDIO_SAMPLER: &str = "strobe_ShadertoyAudio";
/// The black cube map's sampler name: a cube map input whose faces are
/// not all there reads it (D553).
pub(super) const BLACK_CUBE: &str = "st_black_cube";
/// The keyboard image's sampler name: Shadertoy's 256x3 keyboard
/// texture with every key up (D553).
pub(super) const KEYBOARD_IMAGE: &str = "st_keyboard";
/// Where the keyboard image lives.
pub(super) const KEYBOARD_FILE: &str = "images/st_keyboard.png";
/// The input id Shadertoy gives a `cubemap` input that reads the shader's
/// own cube-map pass (Cube A) rather than a picture (`effect.js`'s
/// `assetID_to_cubemapBuferID`).
pub(super) const CUBE_A_INPUT_ID: &str = "4dX3Rr";

/// The Image pass's file.
pub(super) const IMAGE_FILE: &str = "main.glsl";

/// The pass target for Shadertoy buffer `letter` (0 is A).
pub(super) fn buffer_target(letter: usize) -> String {
    format!("st_buf_{}", letter_name(letter).to_ascii_lowercase())
}

/// The pass file for Shadertoy buffer `letter`.
pub(super) fn buffer_file(letter: usize) -> String {
    format!(
        "passes/buffer_{}.glsl",
        letter_name(letter).to_ascii_lowercase()
    )
}

/// The sampler name of the `n`th distinct texture.
pub(super) fn image_name(n: usize) -> String {
    format!("st_tex{n}")
}

/// The sampler name of the `n`th alias of a buffer's target: a second name
/// for a buffer read with sampler settings of its own (I-15, D940).
pub(super) fn alias_name(n: usize) -> String {
    format!("st_alias{n}")
}

/// The sampler name of the `n`th distinct cube map.
pub(super) fn cube_name(n: usize) -> String {
    format!("st_cube{n}")
}

/// The six face pictures of the cube map whose first face is `src`, in
/// Shadertoy's order: `src` itself, then `_1` to `_5` before the extension
/// (`effect.js` `NewTexture`, which uploads picture `i` to GL face `i`:
/// +X, -X, +Y, -Y, +Z, -Z). With no `.` in the last segment the suffix
/// goes on the end; Shadertoy would put it before the last `.` anywhere
/// in the path, which only differs for a name it never serves.
pub(super) fn cube_face_sources(src: &str) -> [String; 6] {
    let (path, rest) = match src.find(['?', '#']) {
        Some(at) => src.split_at(at),
        None => (src, ""),
    };
    let segment_start = path.rfind('/').map_or(0, |at| at + 1);
    let dot = path
        .get(segment_start..)
        .and_then(|segment| segment.rfind('.'))
        .map(|at| segment_start + at);
    std::array::from_fn(|face| match (face, dot) {
        (0, _) => src.to_string(),
        (_, Some(dot)) => {
            let (stem, extension) = path.split_at(dot);
            format!("{stem}_{face}{extension}{rest}")
        }
        (_, None) => format!("{path}_{face}{rest}"),
    })
}

/// `A` to `D` (and `?` beyond, which validation prevents).
pub(super) fn letter_name(letter: usize) -> char {
    char::from(b'A'.wrapping_add(u8::try_from(letter).unwrap_or(0xff)))
}

/// Every name the converter may declare in a scene, for clash checking.
pub(super) fn reserved() -> Vec<String> {
    let mut names: Vec<String> = [
        SPEED,
        AUDIO_TIME,
        BASS_FLASH,
        ZOOM,
        HUE,
        MOUSE_PAD,
        MOUSE_CLICK,
        CLOCK_TARGET,
        FRAME_TARGET,
        BLACK_IMAGE,
        BLACK_CUBE,
        KEYBOARD_IMAGE,
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    names.extend((0..4).map(buffer_target));
    names.extend((0..16).map(image_name));
    names.extend((0..16).map(alias_name));
    names.extend((0..16).map(cube_name));
    names
}

/// A file-system-safe, lower-case slug of `text`: letters and digits, with
/// runs of anything else collapsed to one `-`.
pub(super) fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let capped: String = out.chars().take(40).collect();
    capped.trim_end_matches('-').to_string()
}

/// The most id characters a folder name keeps. Real ids are six; the
/// JSON's can be anything, and a file name has 255 bytes.
const MAX_ID_IN_NAME: usize = 32;

/// Names Windows keeps for devices whatever follows the first dot, so a
/// folder called `con.synScene` cannot be made.
const WINDOWS_DEVICES: [&str; 24] = [
    "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
    "COM8", "COM9", "LPT0", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// The part of an id a folder name keeps.
fn id_in_name(id: &str) -> String {
    id.chars()
        .filter(char::is_ascii_alphanumeric)
        .take(MAX_ID_IN_NAME)
        .collect()
}

/// How [`folder_name`] ends for `id`, whatever the title: `-<id>.synScene`.
pub(super) fn folder_ending(id: &str) -> String {
    format!("-{}.synScene", id_in_name(id))
}

/// Whether `relative` (a path inside a scene folder, `/`-separated) is one
/// the converter writes itself, so an old one is stale after a new import
/// and anything else in the folder is a person's (D1149). A texture is not
/// listed: which files are textures depends on the shader.
pub(super) fn is_generated_file(relative: &str) -> bool {
    let lower = relative.to_ascii_lowercase();
    lower == IMAGE_FILE
        || lower == "scene.json"
        || lower == "shadertoy.json"
        || lower == CLOCK_FILE
        || (0..4).any(|letter| lower == buffer_file(letter))
        || lower
            .strip_prefix("images/")
            .is_some_and(is_generated_image)
}

/// `<slug>-<id>.synScene`, or whichever half exists.
pub(super) fn folder_name(title: &str, id: Option<&str>) -> String {
    let slug = slug(title);
    let id = id.map(id_in_name);
    let stem = match (slug.is_empty(), id.as_deref()) {
        (true, None | Some("")) => "shadertoy".to_string(),
        (true, Some(id)) => format!("shadertoy-{id}"),
        (false, None | Some(""))
            if WINDOWS_DEVICES.contains(&slug.to_ascii_uppercase().as_str()) =>
        {
            format!("shadertoy-{slug}")
        }
        (false, None | Some("")) => slug,
        (false, Some(id)) => format!("{slug}-{id}"),
    };
    format!("{stem}.synScene")
}

/// Whether `file`, a name under `images/`, is one the converter may write
/// there itself, ignoring case: the black placeholder or any other `st_`
/// file ([`BLACK_FILE`]), or the pending list. A texture is never given one.
pub(super) fn is_generated_image(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    lower.starts_with("st_") || lower == PENDING_FILE_NAME
}

/// `file` with `-<number>` before its extension (`x.png` -> `x-2.png`), or
/// at the end when it has none.
pub(super) fn numbered_file(file: &str, number: usize) -> String {
    match file.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => format!("{stem}-{number}.{extension}"),
        Some(_) | None => format!("{file}-{number}"),
    }
}

/// A safe file name for a downloaded asset: the part of `src` after the
/// last `/`, with anything outside `[A-Za-z0-9._-]` replaced by `_`.
pub(super) fn asset_file_name(src: &str) -> String {
    let base = src
        .split(['?', '#'])
        .next()
        .unwrap_or(src)
        .rsplit('/')
        .next()
        .unwrap_or(src);
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    // Windows drops a dot at the end, so the scene would name another file.
    let cleaned = shortened(cleaned.trim_matches('.'));
    if cleaned.is_empty() {
        return "asset".to_string();
    }
    // Windows keeps `con.png` and `nul.jpg` for its devices, whatever follows
    // the first dot: writing one sends the texture to the device, and the
    // import reads black without saying why.
    let device = cleaned
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if WINDOWS_DEVICES.contains(&device.as_str()) {
        format!("tex-{cleaned}")
    } else {
        cleaned
    }
}

/// The most characters a texture's file name keeps: a stranger's address can
/// hold any number, a file name has 255 and Windows' whole path 260.
const MAX_ASSET_NAME: usize = 100;

/// `name`, all ASCII, cut to [`MAX_ASSET_NAME`] with its extension kept.
fn shortened(name: &str) -> String {
    /// More than any picture's extension has.
    const MAX_EXTENSION: usize = 8;
    if name.len() <= MAX_ASSET_NAME {
        return name.to_string();
    }
    match name.rsplit_once('.') {
        Some((stem, extension)) if extension.len() <= MAX_EXTENSION => {
            let room = MAX_ASSET_NAME - extension.len() - 1;
            let stem: String = stem.chars().take(room).collect();
            format!("{}.{extension}", stem.trim_end_matches('.'))
        }
        Some(_) | None => {
            let cut: String = name.chars().take(MAX_ASSET_NAME).collect();
            cut.trim_end_matches('.').to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_title_and_id_make_one_safe_folder_name() -> anyhow::Result<()> {
        // A property test (D539): the title and id come from a stranger's
        // export, and the name is joined onto the scene library, so it must
        // be one plain path component whatever they hold: no separator, no
        // `..`, nothing Windows refuses, and short.
        use proptest::prelude::*;
        use proptest::test_runner::{Config, FileFailurePersistence, TestRunner};
        let text = prop_oneof![
            ".{0,80}",
            "[./\\\\:*?\"<>|a-zA-Z0-9 ]{0,40}",
            Just("CON".to_owned()),
            Just("..".to_owned()),
            Just("lpt1".to_owned()),
        ];
        let mut runner = TestRunner::new(Config {
            cases: 2048,
            failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
                "src/convert/names.proptest-regressions",
            ))),
            ..Config::default()
        });
        runner
            .run(&(text.clone(), prop::option::of(text)), |(title, id)| {
                let name = folder_name(&title, id.as_deref());
                let stem = name.strip_suffix(".synScene").unwrap_or("");
                prop_assert!(!stem.is_empty(), "a stem: {name:?}");
                prop_assert!(
                    stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
                    "only letters, digits and hyphens: {name:?}"
                );
                prop_assert!(
                    !WINDOWS_DEVICES.contains(&stem.to_ascii_uppercase().as_str()),
                    "not a device name: {name:?}"
                );
                prop_assert!(name.len() <= 100, "short: {name:?}");
                Ok(())
            })
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    #[test]
    fn slugs_are_safe_and_short() {
        assert_eq!(
            slug("Creation by Silexars!"),
            "creation-by-silexars",
            "words"
        );
        assert_eq!(
            slug("  --Hello__World--  "),
            "hello-world",
            "edges and runs"
        );
        assert_eq!(slug("\u{3c0}\u{3c0}"), "", "nothing ASCII");
        assert_eq!(slug(&"a".repeat(100)).len(), 40, "capped");
    }

    #[test]
    fn folder_names_combine_title_and_id() {
        assert_eq!(
            folder_name("Tunnel Lights", Some("XsXXDn")),
            "tunnel-lights-XsXXDn.synScene",
            "both"
        );
        assert_eq!(folder_name("Tunnel", None), "tunnel.synScene", "no id");
        assert_eq!(
            folder_name("\u{3c0}", Some("abc123")),
            "shadertoy-abc123.synScene",
            "no slug"
        );
        assert_eq!(folder_name("", None), "shadertoy.synScene", "nothing");
        assert_eq!(
            folder_name("x", Some("../..")),
            "x.synScene",
            "an id cannot escape the folder"
        );
    }

    #[test]
    fn a_title_that_is_a_windows_device_name_gets_a_folder_windows_can_make() {
        // `CON.synScene` is the console on Windows 10, whatever the
        // extension; with an id the stem is `con-ID` and safe.
        for title in ["CON", "nul", "Aux", "prn", "COM1", "lpt9"] {
            let name = folder_name(title, None);
            let stem = name.split('.').next().unwrap_or_default();
            assert!(
                !WINDOWS_DEVICES.contains(&stem.to_ascii_uppercase().as_str()),
                "{title} -> {name}"
            );
        }
        assert_eq!(
            folder_name("Con", Some("XsXXDn")),
            "con-XsXXDn.synScene",
            "with an id nothing changes"
        );
        assert_eq!(
            folder_name("Console", None),
            "console.synScene",
            "only the exact names"
        );
    }

    #[test]
    fn a_long_id_or_title_still_gives_a_short_tidy_folder_name() {
        // The id comes from the JSON; a file system refuses a name of more
        // than 255 bytes, which failed the import.
        let name = folder_name("Tunnel", Some(&"Ab1".repeat(200)));
        assert!(name.len() <= 100, "{} bytes: {name}", name.len());
        assert!(name.starts_with("tunnel-Ab1"), "{name}");
        // Cutting a title at 40 characters must not leave a dash before
        // the id's own dash.
        let title = format!("{} b", "a".repeat(39));
        assert_eq!(
            folder_name(&title, Some("XsXXDn")),
            format!("{}-XsXXDn.synScene", "a".repeat(39)),
            "no double dash"
        );
    }

    #[test]
    fn asset_names_cannot_escape_images() {
        assert_eq!(
            asset_file_name("/media/a/585f95.jpg"),
            "585f95.jpg",
            "plain"
        );
        assert_eq!(
            asset_file_name("https://x.test/a/b/pic.png?v=2"),
            "pic.png",
            "url with query"
        );
        assert_eq!(
            asset_file_name("../../etc/passwd"),
            "passwd",
            "traversal drops to a base name"
        );
        assert_eq!(asset_file_name("/a/.hidden"), "hidden", "no leading dots");
        assert_eq!(
            asset_file_name("/a/we ird$.png"),
            "we_ird_.png",
            "odd characters"
        );
        assert_eq!(asset_file_name("/"), "asset", "nothing left");
        assert_eq!(asset_file_name("/a/pic."), "pic", "no dot at the end");
    }

    #[test]
    fn a_texture_never_gets_a_name_windows_cannot_keep() {
        for (src, name) in [
            ("/media/con.png", "tex-con.png"),
            ("/media/NUL.jpg", "tex-NUL.jpg"),
            ("/media/com1", "tex-com1"),
            ("/media/aux.old.png", "tex-aux.old.png"),
            ("/media/console.png", "console.png"),
        ] {
            assert_eq!(asset_file_name(src), name, "{src}");
        }
        let long = asset_file_name(&format!("/media/{}.png", "a".repeat(400)));
        assert!(
            long.len() == MAX_ASSET_NAME && long.ends_with("a.png"),
            "a long name is cut and stays a PNG: {long}"
        );
        let no_extension = asset_file_name(&format!("/media/x.{}", "b".repeat(400)));
        assert_eq!(no_extension.len(), MAX_ASSET_NAME, "{no_extension}");
    }

    #[test]
    fn cube_faces_are_named_as_shadertoy_names_them() {
        let faces = cube_face_sources("/media/a/0123abcd.jpg");
        assert_eq!(
            faces,
            [
                "/media/a/0123abcd.jpg",
                "/media/a/0123abcd_1.jpg",
                "/media/a/0123abcd_2.jpg",
                "/media/a/0123abcd_3.jpg",
                "/media/a/0123abcd_4.jpg",
                "/media/a/0123abcd_5.jpg",
            ]
            .map(String::from),
            "the first face as given, then _1 to _5 before the extension"
        );
        assert_eq!(
            cube_face_sources("https://x.test/v1.2/sky.png?v=3")[4],
            "https://x.test/v1.2/sky_4.png?v=3",
            "the extension of the file, not of a folder, and the query kept"
        );
        assert_eq!(
            cube_face_sources("/media/a/sky")[2],
            "/media/a/sky_2",
            "no extension: on the end"
        );
    }

    #[test]
    fn letters_and_targets_follow_shadertoy() {
        assert_eq!(buffer_target(0), "st_buf_a", "A");
        assert_eq!(buffer_file(3), "passes/buffer_d.glsl", "D");
    }
}

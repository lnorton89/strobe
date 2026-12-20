// ============================================================================
// Module:       strobe_scene::json
// Description:  scene.json exactly as written: the raw serde shape, tolerant of
//               what real scenes contain, before any validation.
//
// Dependencies: serde, serde_json, log
// ============================================================================

//! The raw `scene.json`.
//!
//! These types mirror the file, not the meaning: every field is optional
//! and every number that SSF allows to be an array is a [`Components`].
//! Validation — is this control type real, does the default have the
//! right arity, is the name a GLSL identifier — happens in
//! [`crate::scene`], where an error can say what is wrong in terms of the
//! scene rather than in terms of serde.
//!
//! Unknown keys are ignored rather than rejected. Real scenes carry keys
//! Strobe does not use (an `X_STROBE` block among them: Strobe's own
//! extensions are root keys instead, D90), and a scene that loads in
//! Synesthesia should not fail here because it carries one more key than
//! this file lists.

use serde::Deserialize;

/// A list of numbers the scene sends to its shader as written, with every
/// one an `f32` cannot hold replaced by `0.0` (D721).
///
/// JSON numbers are read as `f64` and narrowed, so `1e40` arrives here as
/// an infinite `f32`; kept, it would reach the shader as `inf`. Each entry
/// keeps its place (a dropdown's labels still line up, a hard transition's
/// weights stay as listed), and the author gets one warning naming `what`.
pub(crate) fn finite_values(what: &str, values: &[f32]) -> Vec<f32> {
    let overflowing = values.iter().filter(|value| !value.is_finite()).count();
    if overflowing > 0 {
        log::warn!(
            "{what}: {overflowing} of {} VALUES too large for a 32-bit float; using 0",
            values.len()
        );
    }
    values
        .iter()
        .map(|value| if value.is_finite() { *value } else { 0.0 })
        .collect()
}

/// One number or several: SSF writes `"DEFAULT": 0.5` for a slider and
/// `"DEFAULT": [0.5, 0.5]` for an xy pad, under the same key.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Components {
    /// A single number.
    One(f32),
    /// An array of numbers.
    Many(Vec<f32>),
}

impl Components {
    /// The components as a slice-like vector.
    pub fn to_vec(&self) -> Vec<f32> {
        match self {
            Self::One(value) => vec![*value],
            Self::Many(values) => values.clone(),
        }
    }
}

/// A JSON number, or a string holding one, as an `f32`; `what` names the
/// key for the warning when it was a string (C-13, D1021).
fn number_or_numeric_string<E: serde::de::Error>(
    what: &str,
    value: &serde_json::Value,
) -> Result<f32, E> {
    match value {
        serde_json::Value::Number(number) => number
            .as_f64()
            .map(|n| n as f32)
            .ok_or_else(|| E::custom(format!("{what}: not a number"))),
        serde_json::Value::String(text) => match text.trim().parse::<f32>() {
            Ok(number) if number.is_finite() => {
                log::warn!("{what}: the string {text:?} is read as the number {number}");
                Ok(number)
            }
            Ok(_) | Err(_) => Err(E::custom(format!(
                "{what}: the string {text:?} is not a number"
            ))),
        },
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Array(_)
        | serde_json::Value::Object(_) => Err(E::custom(format!(
            "{what}: expected a number, found {value}"
        ))),
    }
}

/// One of `Components`, read as Synesthesia 1.25.4 reads it (C-13, D1021,
/// measured on its GUI, Q35): numbers as written, and a string holding a
/// number (`"MIN": "0"`) as that number, with one warning. With `bool_ok`
/// (a `DEFAULT`), `true` and `false` read as 0, off, as a toggle's
/// `"DEFAULT": true` does there. Anything else is still an error.
fn lenient_components<'de, D>(
    what: &'static str,
    bool_ok: bool,
    deserializer: D,
) -> Result<Option<Components>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::Bool(flag)) if bool_ok => {
            log::warn!("{what}: the boolean {flag} is read as 0 (off)");
            Some(Components::One(0.0))
        }
        Some(serde_json::Value::Array(items)) => Some(Components::Many(
            items
                .iter()
                .map(|item| number_or_numeric_string::<D::Error>(what, item))
                .collect::<Result<_, _>>()?,
        )),
        Some(other) => Some(Components::One(
            number_or_numeric_string::<D::Error>(what, &other).map_err(D::Error::custom)?,
        )),
    })
}

fn lenient_default<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Components>, D::Error> {
    lenient_components("DEFAULT", true, deserializer)
}

fn lenient_min<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Components>, D::Error> {
    lenient_components("MIN", false, deserializer)
}

fn lenient_max<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Components>, D::Error> {
    lenient_components("MAX", false, deserializer)
}

fn lenient_def_color<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Components>, D::Error> {
    lenient_components("DEF_COLOR", false, deserializer)
}

/// Dropdown labels, where a number is shown as `option N` (N from 1), as
/// Synesthesia 1.25.4 shows `"LABELS": [1, 2, 4]` (C-13, D1021). One
/// warning for the list; a label that is neither is an error.
fn lenient_labels<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<String>>, D::Error> {
    use serde::de::Error as _;
    let Some(items) = Option::<Vec<serde_json::Value>>::deserialize(deserializer)? else {
        return Ok(None);
    };
    let mut numbers = 0_usize;
    let mut labels = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        match item {
            serde_json::Value::String(text) => labels.push(text.clone()),
            serde_json::Value::Number(_) => {
                numbers += 1;
                labels.push(format!("option {}", index + 1));
            }
            serde_json::Value::Null
            | serde_json::Value::Bool(_)
            | serde_json::Value::Array(_)
            | serde_json::Value::Object(_) => {
                return Err(D::Error::custom(format!(
                    "LABELS: expected a string, found {item}"
                )));
            }
        }
    }
    if numbers > 0 {
        log::warn!("LABELS: {numbers} numbers are shown as \"option N\"");
    }
    Ok(Some(labels))
}

/// A pass flag, where the number 1 (any non-zero) is `true` and 0 is
/// `false`, as `"FLOAT": 1` is in Synesthesia 1.25.4 (C-13, D1021), with
/// one warning.
fn lenient_flag<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<bool>, D::Error> {
    use serde::de::Error as _;
    Ok(
        match Option::<serde_json::Value>::deserialize(deserializer)? {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::Bool(flag)) => Some(flag),
            Some(serde_json::Value::Number(number)) => {
                let on = number.as_f64().is_some_and(|n| n != 0.0);
                log::warn!("a pass flag given as the number {number} is read as {on}");
                Some(on)
            }
            Some(other) => {
                return Err(D::Error::custom(format!(
                    "a pass flag: expected true or false, found {other}"
                )));
            }
        },
    )
}

/// A pass dimension: pixels as a number, or a string such as `"$WIDTH/2"`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum RawSize {
    /// Absolute pixels at the scene's design resolution.
    Pixels(f32),
    /// An expression over `$WIDTH` / `$HEIGHT`.
    Expr(String),
}

/// Reads `null` as the field's default. Real scenes write
/// `"HARD_TRANSITIONS": null` where they mean "none" (D196).
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}

/// The whole file.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", default)]
pub struct RawScene {
    /// Display name.
    pub title: Option<String>,
    /// Author credit.
    pub credit: Option<String>,
    /// Free text.
    pub description: Option<String>,
    /// Thumbnail path, relative to the folder.
    pub image_path: Option<String>,
    /// Design width in pixels.
    pub width: Option<f32>,
    /// Design height in pixels.
    pub height: Option<f32>,
    /// The controls, in UI order.
    #[serde(deserialize_with = "null_as_default")]
    pub controls: Vec<RawControl>,
    /// Render passes, in execution order. Empty means one implicit pass.
    #[serde(deserialize_with = "null_as_default")]
    pub passes: Vec<RawPass>,
    /// Still images bound as samplers.
    #[serde(deserialize_with = "null_as_default")]
    pub images: Vec<RawImage>,
    /// Cube maps bound as samplers.
    #[serde(deserialize_with = "null_as_default")]
    pub cubemaps: Vec<RawCubemap>,
    /// Uniforms that jump to a new listed value on a song change.
    #[serde(deserialize_with = "null_as_default")]
    pub hard_transitions: Vec<RawHardTransition>,
    /// One-hot uniform families that crossfade on a song change.
    #[serde(deserialize_with = "null_as_default")]
    pub smooth_transitions: Vec<RawSmoothTransition>,
    /// The picture behind `syn_Media`: a still image, or a folder of images
    /// played as a sequence (a Strobe extension, D186).
    pub media: Option<RawMedia>,
    /// One GLSL file per pass, final pass included, instead of one
    /// `main.glsl` for all of them (a Strobe extension).
    pub pass_sources: Option<Vec<String>>,
    /// Where an imported scene came from (a Strobe extension).
    pub source: Option<RawSource>,
    /// Labels for finding and generating (`["dark", "tunnel"]`). Kept as
    /// raw JSON: [`crate::tags::from_value`] reads any shape without
    /// failing the scene.
    pub tags: Option<serde_json::Value>,
}

/// The `SOURCE` block: provenance for a scene converted from elsewhere.
///
/// Every field is free text for people to read; nothing here changes how
/// the scene renders. Unknown keys inside it are ignored like everywhere
/// else, so an importer can record more than this lists.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "snake_case", default)]
pub struct RawSource {
    /// What it was converted from, e.g. `shadertoy`.
    pub kind: Option<String>,
    /// The identifier at the origin (a Shadertoy shader id).
    pub id: Option<String>,
    /// Where to find the original.
    pub url: Option<String>,
    /// The original author.
    pub author: Option<String>,
    /// The original title.
    pub name: Option<String>,
    /// What is known (and not known) about the licence.
    pub license_note: Option<String>,
}

/// One `HARD_TRANSITIONS` entry.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", default)]
pub struct RawHardTransition {
    /// The uniform it drives.
    pub uniform: String,
    /// The values it chooses between.
    pub values: Vec<f32>,
}

/// One `SMOOTH_TRANSITIONS` entry.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", default)]
pub struct RawSmoothTransition {
    /// The family of uniforms, exactly one of which is "on".
    pub uniforms: Vec<String>,
    /// Crossfade length in seconds.
    pub duration: Option<f32>,
}

/// One cube map.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", default)]
pub struct RawCubemap {
    /// The sampler name.
    pub name: String,
    /// Six face paths: +X, -X, +Y, -Y, +Z, -Z.
    pub paths: Vec<String>,
    /// Shadertoy's `vflip` on a cube map: each face flipped top to bottom
    /// and the +Y and -Y faces swapped (D553). Off when absent.
    pub vflip: bool,
}

/// The `MEDIA` key: a bare path, or an object with options.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum RawMedia {
    /// `"MEDIA": "media/backdrop.png"`.
    Path(String),
    /// `"MEDIA": { "PATH": "frames", "FPS": 12 }`.
    Full(RawMediaOptions),
    /// Synesthesia's form, `"MEDIA": [ { "FILTER": "linear", "WRAP": "clamp" } ]`:
    /// input slots with sampler settings and no file (D193).
    Slots(Vec<RawMediaOptions>),
}

/// The object form of `MEDIA`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", default)]
pub struct RawMediaOptions {
    /// A file (a still image) or a folder (a sequence), relative to the
    /// scene folder.
    pub path: String,
    /// Sequence rate in frames per second. Absent means 24.
    pub fps: Option<f32>,
    /// Whether a sequence repeats. Absent means `true`.
    #[serde(rename = "LOOP")]
    pub looping: Option<bool>,
    /// `repeat`, `clamp` or `mirror`. Absent means `clamp`.
    pub wrap: Option<String>,
    /// `linear`, `nearest` or `mipmap`. Absent means `linear`.
    pub filter: Option<String>,
    /// Flip on load so `_uv` reads it upright. Absent means `true`.
    pub vflip: Option<bool>,
}

/// One control.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", default)]
pub struct RawControl {
    /// Becomes the uniform name.
    pub name: String,
    /// Base type plus modifiers, e.g. `"slider smooth"`.
    #[serde(rename = "TYPE", deserialize_with = "null_as_default")]
    pub ty: String,
    /// Initial value.
    #[serde(deserialize_with = "lenient_default")]
    pub default: Option<Components>,
    /// Lower bound(s).
    #[serde(deserialize_with = "lenient_min")]
    pub min: Option<Components>,
    /// Upper bound(s).
    #[serde(deserialize_with = "lenient_max")]
    pub max: Option<Components>,
    /// Smoothing amount: roughly `1 / PARAMS` frames to converge.
    pub params: Option<f32>,
    /// Group in the UI, and the unit `randomizeGroup` acts on.
    pub ui_group: Option<String>,
    /// Tooltip text.
    pub description: Option<String>,
    /// Dropdown labels.
    #[serde(deserialize_with = "lenient_labels")]
    pub labels: Option<Vec<String>>,
    /// Dropdown values.
    pub values: Option<Vec<f32>>,
    /// Color default, an alternative spelling to `DEFAULT`.
    #[serde(deserialize_with = "lenient_def_color")]
    pub def_color: Option<Components>,
}

/// One render pass.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", default)]
pub struct RawPass {
    /// The sampler name later passes (and next frame) read this pass by.
    pub target: Option<String>,
    /// Width override.
    pub width: Option<RawSize>,
    /// Height override.
    pub height: Option<RawSize>,
    /// Float storage instead of 8-bit. SSF's default is float.
    #[serde(deserialize_with = "lenient_flag")]
    pub float: Option<bool>,
    /// Keep last frame readable from this pass itself.
    #[serde(deserialize_with = "lenient_flag")]
    pub double_buffer: Option<bool>,
    /// `repeat`, `clamp` or `mirror`.
    pub wrap: Option<String>,
    /// `linear`, `nearest` or `mipmap`.
    pub filter: Option<String>,
    /// Store this pass in 32-bit float whatever precision the player
    /// defaults to, for a pass that integrates values 16 bits cannot hold
    /// (a Strobe extension).
    #[serde(deserialize_with = "lenient_flag")]
    pub full_precision: Option<bool>,
    /// Keep `WIDTH` x `HEIGHT` as absolute pixels, whatever the output
    /// size or render scale (a Strobe extension, D191). For simulations,
    /// whose look depends on their grid.
    #[serde(deserialize_with = "lenient_flag")]
    pub fixed_size: Option<bool>,
    /// Keep what this pass holds when a resize restarts the passes that
    /// read it, as long as its own size does not change (a Strobe
    /// extension, D495). For a pass that carries state over time: a
    /// Shadertoy import's clock.
    #[serde(deserialize_with = "lenient_flag")]
    pub keep_on_resize: Option<bool>,
    /// Other names this pass's target is read by, each with a wrap and
    /// filter of its own (a Strobe extension, I-15): Shadertoy sets those
    /// per input channel, so two channels may read one buffer differently.
    pub aliases: Vec<RawAlias>,
}

/// One more sampler name for a pass's target.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", default)]
pub struct RawAlias {
    /// The sampler name.
    pub name: String,
    /// `repeat`, `clamp` or `mirror`. Absent means the pass's own.
    pub wrap: Option<String>,
    /// `linear`, `nearest` or `mipmap`. Absent means the pass's own.
    pub filter: Option<String>,
}

/// One image.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", default)]
pub struct RawImage {
    /// The sampler name.
    pub name: String,
    /// Path relative to the scene folder.
    pub path: String,
    /// `repeat`, `clamp` or `mirror`. Absent means `repeat`.
    pub wrap: Option<String>,
    /// `linear`, `nearest` or `mipmap`. Absent means `mipmap`.
    pub filter: Option<String>,
    /// Flip the file vertically on load so `_uv` reads it upright. Absent
    /// means `true`.
    pub vflip: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn a_scalar_and_an_array_both_read_as_components() -> Result<()> {
        let one: Components = serde_json::from_str("0.5")?;
        let many: Components = serde_json::from_str("[0.5, 1]")?;
        assert_eq!(one.to_vec(), vec![0.5], "a bare number is one component");
        assert_eq!(
            many.to_vec(),
            vec![0.5, 1.0],
            "an array keeps its components"
        );
        Ok(())
    }

    #[test]
    fn unknown_keys_are_ignored() -> Result<()> {
        let scene: RawScene = serde_json::from_str(
            r#"{ "TITLE": "t", "SOMETHING_NEW": 1, "X_STROBE": { "TAGS": [] } }"#,
        )?;
        assert_eq!(scene.title.as_deref(), Some("t"), "known keys still read");
        Ok(())
    }

    #[test]
    fn a_pass_size_reads_as_pixels_or_an_expression() -> Result<()> {
        let pass: RawPass =
            serde_json::from_str(r#"{ "TARGET": "a", "WIDTH": 512, "HEIGHT": "$HEIGHT/2" }"#)?;
        assert_eq!(pass.width, Some(RawSize::Pixels(512.0)), "numeric width");
        assert_eq!(
            pass.height,
            Some(RawSize::Expr("$HEIGHT/2".to_string())),
            "expression height"
        );
        Ok(())
    }
}

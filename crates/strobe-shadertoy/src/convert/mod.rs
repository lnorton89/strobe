// ============================================================================
// Module:       strobe_shadertoy::convert
// Description:  Layer (c): converts a Shadertoy shader into the files of a
//               Strobe scene folder, deterministically and without a GPU.
//
// Dependencies: crate::model, crate::dialect, crate::glsl, strobe-scene
// ============================================================================

//! The converter.
//!
//! [`convert`] takes a parsed [`Shader`] and [`Options`] and returns
//! [`Converted`]: the exact bytes of every file in the scene folder, a
//! list of things that were converted with a loss ([`Warning`]), and the
//! assets still to be fetched. It reads no clock, no network and no
//! environment, so the same input gives the same bytes; [`fn@write`] puts the
//! result on disk atomically.
//!
//! ## The scene it builds
//!
//! ```text
//! <name>-<id>.synScene/
//!   scene.json              PASSES, PASS_SOURCES, IMAGES, CONTROLS, SOURCE
//!   main.glsl               the Image pass (also the last PASS_SOURCES entry)
//!   passes/st_clock.glsl    the time and frame passes, only when a pass reads time
//!   passes/buffer_a.glsl    ... one file per Shadertoy buffer, A to D
//!   images/                 textures and cube faces, a 1x1 black PNG, the
//!                           256x3 keyboard PNG, pending-assets.json
//!   shadertoy.json          the original export, verbatim, when supplied
//! ```
//!
//! Each pass file is complete and independent: shim, then `Common`, then
//! that pass's own code, then the entry point (see [`shim`]). That is what
//! lets two buffers define the same helper function (D90).
//!
//! ## Pass order and the read rule
//!
//! Shadertoy runs Buffer A, B, C, D and then Image. A pass reading a
//! buffer that has not run yet this frame sees that buffer's previous
//! frame. Strobe's player does exactly that for pass `j >= i`, so the
//! converter only has to list the passes in Shadertoy's order and mark
//! every buffer that a pass at or before it reads (itself included)
//! `DOUBLE_BUFFER` and `FULL_PRECISION` (I-10): such a buffer is feedback,
//! where Shadertoy's 32-bit floats keep an accumulator moving and a counter
//! exact. A buffer only later passes read has one target, in the player's
//! default half floats. The tests confirm the rule numerically rather than
//! assuming it.
//!
//! ## Cube maps and the keyboard (D553)
//!
//! A `cubemap` input becomes a scene `CUBEMAPS` entry behind `iChannelN`,
//! its six faces fetched as textures are: the input's own picture for
//! +X, then the same name with `_1` to `_5` before the extension for -X,
//! +Y, -Y, +Z and -Z, used as decoded, as Shadertoy uploads them. A
//! sampler that says `vflip` gets the cube's `VFLIP`, which turns each
//! face over and swaps +Y and -Y, as Shadertoy's renderer does. With a
//! face missing the channel reads a black cube and the faces are pending.
//!
//! A `keyboard` input reads a 256x3 image with every key up: Shadertoy's
//! layout, so a shader indexing it by key code compiles and runs, but
//! Strobe gives a scene no key feed, and the import says so.
//!
//! ## What is rejected
//!
//! `sound` and `cubemap` passes, a `cubemap` input reading the cube-map
//! pass, and `volume` inputs cannot be expressed (no audio-synthesis
//! pass, no cube render target, no 3D textures), so they are errors naming
//! the pass and channel (D553). `video` and `webcam` inputs are bound to
//! black with a [`Warning`], because the shader still runs sensibly
//! without them.

mod names;
mod plan;
mod scene_json;
mod shim;
mod write;

use crate::dialect::Note;
use crate::model::Shader;
use std::collections::BTreeMap;
use std::fmt;

pub use write::{WriteError, write};

pub use strobe_scene::glsl::{CLOCK_MARKER, ENTRY_MARKER, TAB_MARKER_PREFIX, TAB_MARKER_SUFFIX};

/// The rate an imported scene's clock runs at, the CPU twin of the clock
/// pass's `strobe_rate()`: `st_speed * mix(1, 0.3 + 2 * bass,
/// st_audio_time)`, from the two controls' current values and
/// `syn_BassLevel`. `None` when `controls` has no `st_speed`, i.e. the
/// scene is not a Shadertoy import.
///
/// The app ticks the scene's controls with it (D246), so a speed control
/// the auto-control engine made from an `iTime * k` term (D125) runs at the
/// same pace as `iTime` and follows `st_speed` like the rest of the shader.
pub fn clock_rate(controls: &strobe_scene::control::ControlBank, bass: f32) -> Option<f32> {
    let value = |name: &str| {
        controls
            .find(name)
            .and_then(|index| controls.output(index))
            .and_then(|values| values.first().copied())
    };
    let speed = value(names::SPEED)?;
    let audio_time = value(names::AUDIO_TIME).unwrap_or(0.0);
    let bass_pace = shim::BASS_FLOOR + shim::BASS_GAIN * bass;
    Some(speed * (1.0 + (bass_pace - 1.0) * audio_time))
}

/// The import control that is where `iMouse` is pressed (I-14), 0 to 1.
pub const MOUSE_PAD_CONTROL: &str = names::MOUSE_PAD;
/// The import control that holds the mouse button down (I-14).
pub const MOUSE_CLICK_CONTROL: &str = names::MOUSE_CLICK;

/// A Shadertoy import's `iTime`, summed on the host in `f64` (D701, I-08).
///
/// The clock pass adds `dt * rate` to an `f32` texel on the GPU, which
/// freezes or drifts hours in at a slow `st_speed` (D393). This sums the same
/// thing in `f64`, with the same restarts: at the scene's time on its first
/// frame, and again whenever the scene's clock goes back (a cue starting it
/// again). The host passes the result as `strobe_ImportClock`, which an
/// import converted since I-08 reads for `iTime`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ImportClock {
    /// The summed clock, and the scene time it was last stepped at.
    state: Option<(f64, f32)>,
}

impl ImportClock {
    /// Steps the clock by the frame's `dt` at `rate` (from [`clock_rate`])
    /// and returns `iTime`. `time` is the scene's time after the step: it
    /// starts the clock on the first frame and restarts it when it goes back
    /// (a cue); otherwise only `dt` advances it, so its f32 rounding does not
    /// jitter the step (I-13).
    pub fn step(&mut self, time: f32, dt: f32, rate: f32) -> f64 {
        let rate = if rate.is_finite() {
            f64::from(rate)
        } else {
            1.0
        };
        let next = match self.state {
            Some((clock, last)) if time >= last => clock + f64::from(dt.max(0.0)) * rate,
            Some(_) | None => f64::from(time),
        };
        self.state = Some((next, time));
        next
    }
}

/// A 1x1 black PNG, bound to channels with nothing to show.
const BLACK_PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x60, 0x60, 0x60, 0xf8,
    0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x80, 0xbb, 0xd1, 0x5b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// A 256x3 8-bit grey PNG, all zero: Shadertoy's keyboard texture with
/// every key up (row 0 held, row 1 pressed this frame, row 2 toggled).
const KEYBOARD_PNG: [u8; 72] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x03, 0x08, 0x00, 0x00, 0x00, 0x00, 0x59, 0xfa, 0x8e,
    0xa0, 0x00, 0x00, 0x00, 0x0f, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x60, 0x18, 0x05, 0xa3,
    0x60, 0x44, 0x03, 0x00, 0x03, 0x03, 0x00, 0x01, 0xb4, 0xe5, 0xf5, 0x42, 0x00, 0x00, 0x00, 0x00,
    0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Where Shadertoy's media paths (`/media/a/<hash>.jpg`) are served from.
const MEDIA_HOST: &str = "https://www.shadertoy.com";

/// What to convert and how.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The scene's title; the shader's own name when absent.
    pub name: Option<String>,
    /// Asset files already fetched, by file name (`<hash>.jpg`). A texture
    /// input whose file is here is copied into `images/`; one whose file
    /// is not here is bound to black and listed as pending.
    pub assets: BTreeMap<String, Vec<u8>>,
    /// Treat a missing asset as an error instead of a warning.
    pub strict_assets: bool,
    /// The JSON the shader was parsed from, kept verbatim as
    /// `shadertoy.json` so the import can be redone offline.
    pub original_json: Option<String>,
    /// Leave a feedback buffer at half-float precision, the player's
    /// default, instead of asking for Shadertoy's 32-bit floats (I-10).
    /// For a slow machine; the default is the full precision.
    pub half_precision_buffers: bool,
}

/// The result of a conversion: everything needed to write the folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Converted {
    /// The scene folder's name, ending in `.synScene`.
    pub folder_name: String,
    /// The scene's title.
    pub title: String,
    /// Every file, by path relative to the folder, in sorted order.
    pub files: BTreeMap<String, Vec<u8>>,
    /// Things converted with a loss.
    pub warnings: Vec<Warning>,
    /// Texture assets the scene wants that were not supplied.
    pub pending_assets: Vec<PendingAsset>,
    /// Dialect rewrites applied to a pass's code, by pass name.
    pub rewrites: Vec<(String, Note)>,
}

/// A texture the scene wants but the caller did not have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAsset {
    /// The pass that reads it.
    pub pass: String,
    /// The channel it is bound to.
    pub channel: u32,
    /// The file name it will have under `images/`.
    pub file: String,
    /// Where to download it.
    pub url: String,
}

/// Something that was converted with a loss.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// A texture asset was not supplied; the channel reads black.
    MissingAsset(PendingAsset),
    /// An input kind with no live equivalent; the channel reads black
    /// (the keyboard: Shadertoy's texture with every key up).
    InputBoundToBlack {
        /// The pass.
        pass: String,
        /// The channel.
        channel: u32,
        /// The input kind as Shadertoy spells it.
        kind: String,
        /// Why, and when it will be supported.
        reason: &'static str,
    },
    /// The code reads a channel nothing is connected to.
    UnboundChannelRead {
        /// The pass.
        pass: String,
        /// The channel.
        channel: u32,
    },
    /// Two passes read one buffer with different sampler settings; the
    /// first reader's settings are used for everyone. No longer produced:
    /// a channel with other settings reads through an alias with its own
    /// sampler object (I-15, D940). Kept so older reports still read.
    SamplerConflict {
        /// The buffer's name.
        buffer: String,
        /// The pass whose settings were not used.
        pass: String,
        /// Its channel.
        channel: u32,
    },
    /// A sampler setting with a value Shadertoy does not define; the
    /// default is used.
    UnknownSamplerValue {
        /// The pass.
        pass: String,
        /// The channel.
        channel: u32,
        /// The setting.
        field: &'static str,
        /// The value as written.
        value: String,
    },
    /// A cube map input asks for a filter other than `mipmap`; Strobe's
    /// cube maps are always mipmapped and linear (D185, D553).
    CubeFilterIgnored {
        /// The pass.
        pass: String,
        /// The channel.
        channel: u32,
        /// The filter as written.
        filter: String,
    },
    /// `srgb: true` on a texture: the texture is sampled as plain data,
    /// not decoded from sRGB, so it will look brighter than on Shadertoy.
    SrgbNotDecoded {
        /// The pass.
        pass: String,
        /// The channel.
        channel: u32,
    },
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingAsset(asset) => write!(
                f,
                "{} channel {}: texture {} was not available, so the channel reads black \
                 (download {})",
                asset.pass, asset.channel, asset.file, asset.url
            ),
            Self::InputBoundToBlack {
                pass,
                channel,
                kind,
                reason,
            } => write!(
                f,
                "{pass} channel {channel}: `{kind}` input reads black ({reason})"
            ),
            Self::UnboundChannelRead { pass, channel } => write!(
                f,
                "{pass}: the code reads iChannel{channel} but nothing is connected to it; \
                 it reads black"
            ),
            Self::SamplerConflict {
                buffer,
                pass,
                channel,
            } => write!(
                f,
                "{pass} channel {channel}: reads {buffer} with different filter/wrap \
                 settings than another pass; the first reader's settings apply to both"
            ),
            Self::UnknownSamplerValue {
                pass,
                channel,
                field,
                value,
            } => write!(
                f,
                "{pass} channel {channel}: unknown sampler {field} `{value}`, using the default"
            ),
            Self::CubeFilterIgnored {
                pass,
                channel,
                filter,
            } => write!(
                f,
                "{pass} channel {channel}: the cube map asks for the `{filter}` filter; \
                 Strobe's cube maps are always mipmapped and linear"
            ),
            Self::SrgbNotDecoded { pass, channel } => write!(
                f,
                "{pass} channel {channel}: the texture is marked sRGB but is not decoded \
                 from sRGB when sampled, so it will look brighter than on Shadertoy"
            ),
        }
    }
}

/// Why a shader could not be converted.
#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    /// There is no `image` pass.
    #[error("the shader has no Image pass")]
    NoImagePass,
    /// There is more than one `image` pass.
    #[error("the shader has {0} Image passes; there must be exactly one")]
    SeveralImagePasses(usize),
    /// Something that cannot be converted.
    #[error("{pass}: {what} is not supported: {reason}")]
    Unsupported {
        /// The pass.
        pass: String,
        /// What was found, e.g. `cubemap input on channel 1`.
        what: String,
        /// Why not.
        reason: &'static str,
    },
    /// A pass has no `mainImage`.
    #[error("{0}: no `mainImage` function found")]
    NoMainImage(String),
    /// More than four buffers, or two with the same letter.
    #[error("buffers: {0}")]
    Buffers(String),
    /// An input's channel is not 0 to 3.
    #[error("{pass}: input on channel {channel}, but Shadertoy has channels 0 to 3")]
    BadChannel {
        /// The pass.
        pass: String,
        /// The channel as written.
        channel: u32,
    },
    /// Two inputs on one channel.
    #[error("{pass}: two inputs on channel {channel}")]
    DuplicateChannel {
        /// The pass.
        pass: String,
        /// The channel.
        channel: u32,
    },
    /// A buffer input that names no buffer of this shader.
    #[error("{pass} channel {channel}: buffer input `{id}` matches no buffer pass")]
    UnresolvedBuffer {
        /// The pass.
        pass: String,
        /// The channel.
        channel: u32,
        /// The input's id (or `src`) as written.
        id: String,
    },
    /// A texture input with no asset path.
    #[error("{pass} channel {channel}: a texture input with no `src` or `filepath`")]
    MissingSrc {
        /// The pass.
        pass: String,
        /// The channel.
        channel: u32,
    },
    /// A texture asset was needed, none was supplied, and the options
    /// asked for that to be an error.
    #[error("{} channel {}: texture {} is missing (download {})", .0.pass, .0.channel, .0.file, .0.url)]
    MissingAsset(PendingAsset),
    /// The shader's own code uses a name the shim generates.
    #[error(
        "{pass}: the code uses the identifier `{name}`, which the importer reserves; \
         rename it in the shader and import again"
    )]
    NameClash {
        /// The pass.
        pass: String,
        /// The identifier.
        name: String,
    },
    /// The generated `scene.json` did not validate. This is a converter
    /// bug (or a title/author the scene format rejects), never the shader.
    #[error("the generated scene did not validate: {0}")]
    InvalidScene(#[from] strobe_scene::SceneError),
}

/// Whether `file`, a name under `images/`, is one the converter writes
/// itself (the black placeholder, the keyboard image, the pending list)
/// rather than a texture the shader brought.
pub(crate) fn is_generated_image(file: &str) -> bool {
    names::is_generated_image(file)
}

/// How the folder of an import of shader `id` ends, whatever its title was.
pub(crate) fn folder_ending(id: &str) -> String {
    names::folder_ending(id)
}

/// Converts `shader`. See the module docs for what comes out.
pub fn convert(shader: &Shader, options: &Options) -> Result<Converted, ConvertError> {
    let plan = plan::build(shader, options)?;
    let title = options
        .name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .or_else(|| shader.info.name.clone().filter(|n| !n.trim().is_empty()))
        .unwrap_or_else(|| "Shadertoy import".to_string());

    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut rewrites = Vec::new();
    let mut layouts = Vec::new();
    for planned in &plan.passes {
        let generated = shim::pass_file(&plan, planned, shader);
        layouts.push(generated.layout);
        files.insert(planned.file.clone(), generated.text.into_bytes());
        for note in &planned.notes {
            rewrites.push((planned.name.clone(), note.clone()));
        }
    }
    if plan.clock {
        files.insert(
            names::CLOCK_FILE.to_string(),
            shim::clock_file().into_bytes(),
        );
    }
    for (file, bytes) in &plan.assets {
        files.insert(format!("images/{file}"), bytes.clone());
    }
    if plan.black_used {
        files.insert(names::BLACK_FILE.to_string(), BLACK_PNG.to_vec());
    }
    if plan.keyboard_used {
        files.insert(names::KEYBOARD_FILE.to_string(), KEYBOARD_PNG.to_vec());
    }
    if !plan.pending.is_empty() {
        files.insert(
            format!("images/{}", names::PENDING_FILE_NAME),
            scene_json::pending_assets(&plan.pending).into_bytes(),
        );
    }
    if let Some(original) = &options.original_json {
        files.insert("shadertoy.json".to_string(), original.clone().into_bytes());
    }

    let json = scene_json::scene(
        &plan,
        shader,
        &title,
        &layouts,
        options.half_precision_buffers,
    );
    // Validate what was generated against the loader's own rules.
    strobe_scene::SceneDef::parse(&json, &title)?;
    files.insert("scene.json".to_string(), json.into_bytes());

    Ok(Converted {
        folder_name: names::folder_name(&title, shader.info.id.as_deref()),
        title,
        files,
        warnings: plan.warnings,
        pending_assets: plan.pending,
        rewrites,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use strobe_scene::control::ControlBank;
    use strobe_scene::scene::SceneDef;

    fn bank(json: &str) -> Result<ControlBank> {
        Ok(ControlBank::new(SceneDef::parse(json, "test")?.controls)?)
    }

    #[test]
    fn the_host_import_clock_keeps_a_slow_speed_hours_in() {
        // D701, I-08: four hours at speed 1, then a slow st_speed. The f32
        // clock pass froze or drifted here (D393); the f64 sum must advance
        // at the set rate to within a frame's step over a further minute.
        const DT: f32 = 1.0 / 60.0;
        // The scene's time as the app hands it over: an exact f64 count of
        // frames, rounded to f32 each frame (the scene clock is exact, D391).
        let scene = |frame: u64| (frame as f64 * f64::from(DT)) as f32;
        for rate in [0.02_f32, 0.05, 0.5, 0.1] {
            let mut host = ImportClock::default();
            let mut gpu = 0.0_f32;
            let hours = 4 * 3600 * 60;
            let mut last = scene(0);
            for frame in 0..=hours {
                let time = scene(frame);
                host.step(time, DT, 1.0);
                gpu += (time - last) * 1.0;
                last = time;
            }
            let start_host = host.step(last, 0.0, 1.0);
            let start_gpu = gpu;
            for frame in hours + 1..=hours + 60 * 60 {
                let next = scene(frame);
                host.step(next, DT, rate);
                gpu += (next - last) * rate;
                last = next;
            }
            let advanced = host.step(last, 0.0, rate) - start_host;
            let want = 60.0 * f64::from(rate);
            assert!(
                (advanced - want).abs() < f64::from(DT),
                "at st_speed {rate}, iTime advanced {advanced} in a minute, wanting {want}"
            );
            // The f32 sum it replaces, for the record: visibly off.
            let gpu_advanced = f64::from(gpu - start_gpu);
            assert!(
                (gpu_advanced - want).abs() > (advanced - want).abs(),
                "the f64 sum ({advanced}) beats the f32 one ({gpu_advanced}) at st_speed {rate}"
            );
        }
    }

    #[test]
    fn the_host_import_clock_restarts_with_the_scene() {
        let mut clock = ImportClock::default();
        assert_eq!(
            clock.step(5.0, 0.5, 2.0),
            5.0,
            "it starts at the scene's time"
        );
        assert_eq!(clock.step(6.0, 1.0, 2.0), 7.0, "then runs at the rate");
        assert_eq!(
            clock.step(1.0, 1.0, 2.0),
            1.0,
            "a cue going back restarts it"
        );
        assert_eq!(
            clock.step(2.0, 1.0, f32::NAN),
            2.0,
            "a rate that is not a number is 1"
        );
    }

    #[test]
    fn the_keyboard_png_is_256_by_3_grey() {
        // IHDR: width, height, bit depth 8, colour type 0 (grey).
        assert_eq!(
            KEYBOARD_PNG.get(16..26),
            Some(&[0, 0, 1, 0, 0, 0, 0, 3, 8, 0][..]),
            "the header says 256x3, 8-bit grey"
        );
    }

    #[test]
    fn the_cpu_rate_is_the_clock_pass_rate() -> Result<()> {
        // The GLSL spells the numbers out; these are what clock_rate uses.
        let glsl = format!(
            "st_speed * mix(1.0, {:.1} + {:.1} * syn_BassLevel, st_audio_time)",
            shim::BASS_FLOOR,
            shim::BASS_GAIN
        );
        assert!(
            shim::clock_file().contains(&glsl),
            "the clock pass computes {glsl}"
        );
        let mut controls = bank(
            r#"{ "CONTROLS": [
                { "NAME": "st_speed", "TYPE": "slider", "MIN": 0, "MAX": 3, "DEFAULT": 1 },
                { "NAME": "st_audio_time", "TYPE": "slider", "MIN": 0, "MAX": 1, "DEFAULT": 0 }
            ] }"#,
        )?;
        assert_eq!(clock_rate(&controls, 0.9), Some(1.0), "defaults: real time");
        let (speed, audio) = (
            controls
                .find("st_speed")
                .ok_or_else(|| anyhow::anyhow!("st_speed"))?,
            controls
                .find("st_audio_time")
                .ok_or_else(|| anyhow::anyhow!("st_audio_time"))?,
        );
        controls.set(speed, None, &[2.0]);
        controls.set(audio, None, &[1.0]);
        controls.tick(0.0);
        let rate = clock_rate(&controls, 0.5).ok_or_else(|| anyhow::anyhow!("a rate"))?;
        assert!(
            (rate - 2.0 * (0.3 + 2.0 * 0.5)).abs() < 1e-5,
            "2 x the bass pace, got {rate}"
        );
        assert_eq!(
            clock_rate(&bank(r#"{ "CONTROLS": [] }"#)?, 0.5),
            None,
            "not an import: no rate"
        );
        Ok(())
    }
}

// ============================================================================
// Module:       strobe_scene::meta
// Description:  The meta controls: output-wide settings (master, brightness,
//               hue, mirror...) as an ordinary control bank, so a script's
//               meta/ writes take the path every other control write takes.
//
// Dependencies: crate::json (RawControl), crate::control (ControlDef, ControlBank)
// ============================================================================

//! Meta controls.
//!
//! In Synesthesia the meta controls sit beside a scene's own controls and
//! apply to the whole output rather than to one scene. Strobe has the ones
//! that act on pixels, audio or the scene: master, brightness, gamma,
//! contrast, hue, saturation, invert, the two mirrors, Limit Colors with its
//! Low Color and High Color, reactivity, audio speed, Transition (a button
//! that fires the scene's song transitions, D489) and Fit or Fill (whether a
//! picture covers the frame or fits inside it, R18). Synesthesia's set, order and
//! methods are read from its engine (R16 in OPEN_QUESTIONS); Strobe follows
//! them (C-01, D578). Alpha Channel and the media group wait for an output
//! that carries alpha and for M-04's overlay. A script reaches the meta
//! controls by a `meta/` prefix or `bank: "meta"` on `setControl` and its
//! relatives.
//!
//! One control is Strobe's own and last in the list: `palette_amount`, how
//! far the picture is put into the palette chosen for the output (D1270).
//! Which palette that is is a name, not a number, so it is kept beside the
//! bank ([`crate::palette::Choice`]) and handed to the stage by
//! [`MetaValues::with_palette`].
//!
//! Strobe models them as a second [`ControlBank`] built from definitions
//! that go through the same validation as a scene's `CONTROLS`
//! ([`ControlDef::from_raw`]). That is deliberate: clamping, toggles
//! snapping to either end, normalised writes, `randomize` and `default`
//! are then the one implementation, and a script write to a meta control
//! travels the same queued-command path as a write to a scene control.
//!
//! **Stored values are Synesthesia's** (D578). The tone controls and the
//! two audio gains hold `0..1` with 0.5 neutral, as Synesthesia stores them,
//! so a preset, a script's `setControl("meta/brightness", 0.5)` and an OSC
//! message mean what they mean there. [`curve`] turns each stored value into
//! the number the stage uses (a brightness multiplier, a gamma exponent).
//! Those functions are the only place the ranges live. They follow the raw
//! ranges Synesthesia's UI shows (R20), except reactivity's and audio
//! speed's, which are still a guess; changing a range changes only its
//! curve, never a stored value.
//!
//! **Names are Synesthesia's** (`vert_mirror`, `hor_mirror`, `low_color`,
//! `high_color`). The names Strobe used before D578 stay working as aliases
//! ([`ControlBank::alias`]), and a preset saved before D578 is converted as
//! it loads ([`from_format_1`]).
//!
//! **Who reads them.** [`MetaValues::read`] snapshots the bank into a plain
//! `Copy` struct each frame without allocating. The renderer's output post
//! stage (`strobe_gfx::post`, D180) applies everything but the audio gains,
//! which the audio path applies (D184).

use crate::control::{ControlBank, ControlDef};
use crate::error::SceneError;
use crate::json::RawControl;
use crate::palette::Ramp;

/// The meta controls, as `scene.json`-style control objects.
///
/// Names are Synesthesia's UI labels with spaces turned into `_`; the
/// script API's matching ignores case, spaces, `_` and `-`, so
/// `meta/Vert Mirror` and `meta/vert_mirror` reach the same one. The tone
/// controls and the gains are stored as Synesthesia stores them, `0..1`
/// with 0.5 neutral; Low Color and High Color default to Synesthesia's own,
/// #5E0808 and #DE800D (R20, read from its UI).
const DEFINITIONS: &str = r#"[
    { "NAME": "master", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 1.0 },
    { "NAME": "invert", "TYPE": "toggle", "DEFAULT": 0, "UI_GROUP": "color" },
    { "NAME": "brightness", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.5, "UI_GROUP": "color" },
    { "NAME": "gamma", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.5, "UI_GROUP": "color" },
    { "NAME": "contrast", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.5, "UI_GROUP": "color" },
    { "NAME": "hue", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.5, "UI_GROUP": "color" },
    { "NAME": "saturation", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.5, "UI_GROUP": "color" },
    { "NAME": "vert_mirror", "TYPE": "toggle", "DEFAULT": 0, "UI_GROUP": "mirror" },
    { "NAME": "hor_mirror", "TYPE": "toggle", "DEFAULT": 0, "UI_GROUP": "mirror" },
    { "NAME": "reactivity", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.5, "UI_GROUP": "audio" },
    { "NAME": "audio_speed", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.5, "UI_GROUP": "audio" },
    { "NAME": "limit_colors", "TYPE": "toggle", "DEFAULT": 0, "UI_GROUP": "limit colors" },
    { "NAME": "low_color", "TYPE": "color", "DEF_COLOR": [0.3686, 0.0314, 0.0314], "UI_GROUP": "limit colors" },
    { "NAME": "high_color", "TYPE": "color", "DEF_COLOR": [0.8706, 0.502, 0.051], "UI_GROUP": "limit colors" },
    { "NAME": "transition", "TYPE": "bang", "UI_GROUP": "scene" },
    { "NAME": "fit_or_fill", "TYPE": "toggle", "DEFAULT": 1, "UI_GROUP": "media" },
    { "NAME": "palette_amount", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 1.0, "UI_GROUP": "palette" }
]"#;

/// The control that says how far the picture is put into the palette, and
/// the title of its group: Strobe's own, not Synesthesia's (D1270).
pub const PALETTE_AMOUNT: &str = "palette_amount";

/// Whether `bank` holds the output's controls, not a scene's.
pub fn is_output(bank: &ControlBank) -> bool {
    bank.defs().iter().any(|def| def.name == "hor_mirror")
        && bank.defs().iter().any(|def| def.name == PALETTE_AMOUNT)
}

/// The group [`PALETTE_AMOUNT`] is in, where the palette picker goes.
pub const PALETTE_GROUP: &str = "palette";

/// Names the meta controls had before D578, and the control each now
/// reaches. Strobe's `horizontal_mirror` drew what Synesthesia's
/// `Vert_Mirror` draws (the left half on the right); its `vertical_mirror`
/// is now Synesthesia's `Hor_Mirror`, which keeps the top half where
/// Strobe's kept the bottom (decision 3 in `docs/research/c01-meta-stage.md`).
pub const ALIASES: [(&str, &str); 4] = [
    ("horizontal_mirror", "vert_mirror"),
    ("vertical_mirror", "hor_mirror"),
    ("limit_low", "low_color"),
    ("limit_high", "high_color"),
];

/// The meta controls that take no reaction (D1222). Master is the
/// operator's fader, and at 0 the output has to stay dark; the two gains
/// set how loud and how fast the reactions themselves hear the music, so
/// one that moved them would be answering itself.
const STILL: [&str; 3] = ["master", "reactivity", "audio_speed"];

/// Positions in [`DEFINITIONS`], which is a fixed list; a test pins each to
/// its name so reading by index is safe and needs no per-frame name lookup.
mod slot {
    pub(super) const MASTER: usize = 0;
    pub(super) const INVERT: usize = 1;
    pub(super) const BRIGHTNESS: usize = 2;
    pub(super) const GAMMA: usize = 3;
    pub(super) const CONTRAST: usize = 4;
    pub(super) const HUE: usize = 5;
    pub(super) const SATURATION: usize = 6;
    pub(super) const VERT_MIRROR: usize = 7;
    pub(super) const HOR_MIRROR: usize = 8;
    pub(super) const REACTIVITY: usize = 9;
    pub(super) const AUDIO_SPEED: usize = 10;
    pub(super) const LIMIT_COLORS: usize = 11;
    pub(super) const LOW_COLOR: usize = 12;
    pub(super) const HIGH_COLOR: usize = 13;
    pub(super) const TRANSITION: usize = 14;
    pub(super) const FIT_OR_FILL: usize = 15;
    pub(super) const PALETTE_AMOUNT: usize = 16;
}

/// How far from its neutral value a number may be and still count as
/// neutral: far below one 8-bit step, so a slider dragged back to its
/// default by hand skips the post stage.
const NEUTRAL_EPSILON: f32 = 1.0e-4;

/// From a stored meta value (`0..1`, 0.5 neutral) to the number the stage
/// uses, and back.
///
/// Each forward curve is monotonic and neutral at 0.5, and clamps its input
/// to `0..1` (a non-finite input reads as 0.5). **The ranges are
/// Synesthesia's**, read from its UI on 2026-12-02 (R20): brightness, gamma,
/// contrast and hue show `0..2` with 1 neutral, saturation `-1..1` with 0
/// neutral, all linear in the stored value. The methods past that are R16's:
/// contrast squared above 1, gamma stretched above 1, saturation scaled by
/// `1 + 2.5 s abs(s)`, hue the displayed value minus 1 in turns. Reactivity
/// and audio speed were not on its panels, so their gain is still Strobe's
/// guess. The inverses exist for presets saved before D578
/// ([`from_format_1`]); each clamps its answer to `0..1`.
pub mod curve {
    fn unit(n: f32) -> f32 {
        if n.is_finite() {
            n.clamp(0.0, 1.0)
        } else {
            0.5
        }
    }

    /// Brightness: a multiplier, black at 0, 1 at 0.5, doubled at 1.
    pub fn brightness(n: f32) -> f32 {
        2.0 * unit(n)
    }

    /// The stored brightness for multiplier `m`.
    pub fn brightness_inverse(m: f32) -> f32 {
        unit(m / 2.0)
    }

    /// Contrast `k`: 0, 1 and 4 at 0, 0.5 and 1; squared above 1.
    pub fn contrast(n: f32) -> f32 {
        let k = 2.0 * unit(n);
        if k > 1.0 { k * k } else { k }
    }

    /// The stored contrast for `k`.
    pub fn contrast_inverse(k: f32) -> f32 {
        let k = k.max(0.0);
        unit(if k > 1.0 { k.sqrt() / 2.0 } else { k / 2.0 })
    }

    /// Gamma `g` (the picture is raised to `1 / g`): Synesthesia shows
    /// `0..2`, so 0, 1 and 3 at 0, 0.5 and 1, stretched above 1 to
    /// `1 + 2(g - 1)`. The stage keeps `1 / g` finite.
    pub fn gamma(n: f32) -> f32 {
        let g = 2.0 * unit(n);
        if g > 1.0 { 1.0 + 2.0 * (g - 1.0) } else { g }
    }

    /// The stored gamma for `g`.
    pub fn gamma_inverse(g: f32) -> f32 {
        if !g.is_finite() || g <= 0.0 {
            return 0.0;
        }
        let shown = if g > 1.0 { 1.0 + (g - 1.0) / 2.0 } else { g };
        unit(shown / 2.0)
    }

    /// Hue: turns added to H. Synesthesia shows `0..2` with 1 neutral, and
    /// the shift is the shown value minus 1: a whole turn either way (R21 saw
    /// 1.50 turn orange into blue, half a turn).
    pub fn hue(n: f32) -> f32 {
        2.0 * unit(n) - 1.0
    }

    /// The stored hue for a shift of `turns`; a shift beyond a whole turn
    /// either way is wrapped into it first.
    pub fn hue_inverse(turns: f32) -> f32 {
        if !turns.is_finite() {
            return 0.5;
        }
        let turns = if turns.abs() > 1.0 {
            (turns + 1.0).rem_euclid(2.0) - 1.0
        } else {
            turns
        };
        unit((turns + 1.0) / 2.0)
    }

    /// Saturation: the factor S is scaled by, `1 + 2.5 s abs(s)` with `s`
    /// from -1 to 1, clamped at 0. As drawn at 0.5 and 3.5 times at 1; the
    /// factor reaches 0 at `s = -sqrt(0.4)`, a stored 0.18, and everything
    /// below that is grey, as R16's formula gives.
    pub fn saturation(n: f32) -> f32 {
        let s = 2.0 * unit(n) - 1.0;
        (1.0 + 2.5 * s * s.abs()).max(0.0)
    }

    /// The stored saturation for factor `f`.
    pub fn saturation_inverse(f: f32) -> f32 {
        let d = f.max(0.0) - 1.0;
        let s = d.signum() * (d.abs() / 2.5).sqrt();
        unit((s + 1.0) / 2.0)
    }

    /// Reactivity and audio speed: a gain, 0 at 0, 1 at 0.5, 2 at 1.
    pub fn gain(n: f32) -> f32 {
        2.0 * unit(n)
    }

    /// The stored value for `gain`.
    pub fn gain_inverse(gain: f32) -> f32 {
        unit(gain / 2.0)
    }
}

/// A meta value as a preset saved before D578 held it, in Strobe's old
/// units and under its old name, turned into today's name and stored value.
///
/// Before D578 brightness was added (`-1..1`), contrast and saturation ran
/// `0..2` with 1 neutral, gamma `0.2..3`, hue `0..1` turns, and reactivity
/// and audio speed `0..2`. Each goes through its curve's inverse, so the
/// picture stays as close as Synesthesia's methods allow: an added
/// brightness `b` becomes the multiplier `1 + b`, and HSV saturation and
/// Limit Colors' ramp are close rather than exact. Master, the toggles and
/// the colours keep their values; old names map through [`ALIASES`]. A name
/// this does not know is returned as it came, and so are values that are
/// not exactly one finite number (none, several, an infinity): converted,
/// they would become a real setting that applying the preset never
/// questions; left as they came, applying reports them and skips the control.
pub fn from_format_1(name: &str, values: &[f32]) -> (String, Vec<f32>) {
    let key = crate::names::normalize(name);
    let renamed = ALIASES
        .iter()
        .find(|(old, _)| crate::names::normalize(old) == key)
        .map_or_else(|| name.to_string(), |(_, new)| (*new).to_string());
    let [first] = values else {
        return (renamed, values.to_vec());
    };
    let first = *first;
    if !first.is_finite() {
        return (renamed, values.to_vec());
    }
    let converted = match key.as_str() {
        "brightness" => Some(curve::brightness_inverse(1.0 + first)),
        "contrast" => Some(curve::contrast_inverse(first)),
        "gamma" => Some(curve::gamma_inverse(first)),
        "hue" => Some(curve::hue_inverse(first)),
        "saturation" => Some(curve::saturation_inverse(first)),
        "reactivity" | "audiospeed" => Some(curve::gain_inverse(first)),
        _ => None,
    };
    match converted {
        Some(value) => (renamed, vec![value]),
        None => (renamed, values.to_vec()),
    }
}

/// The meta controls' current values, as the numbers the stage uses.
///
/// `Default` is neutral: nothing the post stage would change. Toggles are
/// `bool`. These are the curves' outputs ([`curve`]), not the stored
/// `0..1` values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetaValues {
    /// Output level: `1` full, `0` black.
    pub master: f32,
    /// Photographic negative.
    pub invert: bool,
    /// Multiplies every channel, after gamma.
    pub brightness: f32,
    /// Display gamma: the picture is raised to `1 / gamma`.
    pub gamma: f32,
    /// Scale about mid-grey.
    pub contrast: f32,
    /// Turns added to the hue, `-1..1`.
    pub hue: f32,
    /// The factor the HSV saturation is scaled by: `0` grey, `1` as drawn.
    pub saturation: f32,
    /// Synesthesia's Vert Mirror: the left half, mirrored on the right.
    pub vert_mirror: bool,
    /// Synesthesia's Hor Mirror: the top half, mirrored on the bottom.
    pub hor_mirror: bool,
    /// Gain on audio levels and hits (applied by the audio path).
    pub reactivity: f32,
    /// Gain on audio clocks (applied by the audio path).
    pub audio_speed: f32,
    /// Map the picture onto black, Low Color, High Color and white by the
    /// square root of its luminance (Synesthesia's Limit Colors).
    pub limit_colors: bool,
    /// The ramp's second stop.
    pub low_color: [f32; 3],
    /// The ramp's third stop.
    pub high_color: [f32; 3],
    /// The Transition button was pressed this tick: the host fires the
    /// scene's song transitions (D489).
    pub transition: bool,
    /// Fit or Fill: `true` covers the frame with a picture, `false` fits it
    /// inside (`_Fit_or_Fill`, read by `_ratioFix`).
    pub fit_or_fill: bool,
    /// The palette the picture is put into, if one is chosen. Not in the
    /// bank: [`Self::with_palette`] sets it.
    pub palette: Option<Ramp>,
    /// How far: `0` as drawn, `1` all the way.
    pub palette_amount: f32,
}

impl Default for MetaValues {
    fn default() -> Self {
        Self {
            master: 1.0,
            invert: false,
            brightness: 1.0,
            gamma: 1.0,
            contrast: 1.0,
            hue: 0.0,
            saturation: 1.0,
            vert_mirror: false,
            hor_mirror: false,
            reactivity: 1.0,
            audio_speed: 1.0,
            limit_colors: false,
            low_color: [0.3686, 0.0314, 0.0314],
            high_color: [0.8706, 0.502, 0.051],
            transition: false,
            fit_or_fill: true,
            palette: None,
            palette_amount: 1.0,
        }
    }
}

impl MetaValues {
    /// Reads the current (smoothed) output of a bank made by [`bank`],
    /// through the curves. Allocates nothing. A bank of any other shape
    /// reads as neutral.
    pub fn read(bank: &ControlBank) -> Self {
        let stored = |index: usize, fallback: f32| {
            bank.output(index)
                .map(|values| values[0])
                .filter(|v| v.is_finite())
                .unwrap_or(fallback)
        };
        let flag = |index: usize| stored(index, 0.0) >= 0.5;
        let colour = |index: usize, fallback: [f32; 3]| {
            bank.output(index)
                .and_then(|values| values.get(..3))
                .and_then(|rgb| <[f32; 3]>::try_from(rgb).ok())
                .filter(|rgb| rgb.iter().all(|c| c.is_finite()))
                .unwrap_or(fallback)
        };
        let neutral = Self::default();
        Self {
            master: stored(slot::MASTER, neutral.master),
            invert: flag(slot::INVERT),
            brightness: curve::brightness(stored(slot::BRIGHTNESS, 0.5)),
            gamma: curve::gamma(stored(slot::GAMMA, 0.5)),
            contrast: curve::contrast(stored(slot::CONTRAST, 0.5)),
            hue: curve::hue(stored(slot::HUE, 0.5)),
            saturation: curve::saturation(stored(slot::SATURATION, 0.5)),
            vert_mirror: flag(slot::VERT_MIRROR),
            hor_mirror: flag(slot::HOR_MIRROR),
            reactivity: curve::gain(stored(slot::REACTIVITY, 0.5)),
            audio_speed: curve::gain(stored(slot::AUDIO_SPEED, 0.5)),
            limit_colors: flag(slot::LIMIT_COLORS),
            low_color: colour(slot::LOW_COLOR, neutral.low_color),
            high_color: colour(slot::HIGH_COLOR, neutral.high_color),
            transition: flag(slot::TRANSITION),
            fit_or_fill: stored(slot::FIT_OR_FILL, 1.0) >= 0.5,
            palette: None,
            palette_amount: stored(slot::PALETTE_AMOUNT, 1.0).clamp(0.0, 1.0),
        }
    }

    /// These values with the picture put into `palette`.
    #[must_use]
    pub fn with_palette(mut self, palette: Option<Ramp>) -> Self {
        self.palette = palette;
        self
    }

    /// These values with the picture put into `drawn`, whatever the bank says
    /// of how far (D1345).
    #[must_use]
    pub fn with_drawn_palette(mut self, drawn: Option<crate::palette::Drawn>) -> Self {
        self.palette = drawn.map(|(ramp, _)| ramp);
        self.palette_amount = drawn.map_or(self.palette_amount, |(_, amount)| amount);
        self
    }

    /// The palette the stage draws and how far, or `None` when it draws
    /// none: no palette chosen, or an amount too small to see.
    pub fn drawn_palette(&self) -> Option<(Ramp, f32)> {
        self.palette
            .filter(|_| self.palette_amount > NEUTRAL_EPSILON)
            .map(|ramp| (ramp, self.palette_amount.min(1.0)))
    }

    /// Whether the output post stage would leave the picture untouched.
    /// Reactivity, audio speed, Transition and Fit or Fill do not count: the
    /// stage does not draw them.
    pub fn post_is_neutral(&self) -> bool {
        let near = |a: f32, b: f32| (a - b).abs() <= NEUTRAL_EPSILON;
        near(self.master, 1.0)
            && !self.invert
            && near(self.brightness, 1.0)
            && near(self.gamma, 1.0)
            && near(self.contrast, 1.0)
            && (near(self.hue, 0.0) || near(self.hue.abs(), 1.0))
            && near(self.saturation, 1.0)
            && !self.vert_mirror
            && !self.hor_mirror
            && !self.limit_colors
            && self.drawn_palette().is_none()
    }
}

/// The validated meta control definitions, in a fixed order.
pub fn controls() -> Result<Vec<ControlDef>, SceneError> {
    let raw: Vec<RawControl> = serde_json::from_str(DEFINITIONS)?;
    raw.iter().map(ControlDef::from_raw).collect()
}

/// A bank of the meta controls, each at its default, that also answers to
/// the names used before D578 ([`ALIASES`]).
pub fn bank() -> Result<ControlBank, SceneError> {
    let mut bank = ControlBank::new(controls()?)?;
    for (old, new) in ALIASES {
        bank.alias(old, new);
    }
    for name in STILL {
        bank.keep_still(name);
    }
    Ok(bank)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    fn set(bank: &mut ControlBank, name: &str, values: &[f32]) -> Result<()> {
        let index = bank.find(name).ok_or_else(|| anyhow!("no `{name}`"))?;
        bank.set(index, None, values);
        Ok(())
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1.0e-4
    }

    #[test]
    fn master_and_the_gains_take_no_reaction() -> Result<()> {
        use crate::control::react::{Event, Source};
        let mut bank = bank()?;
        for (index, def) in controls()?.iter().enumerate() {
            let source = Source::Event { event: Event::Beat };
            bank.set_reaction(
                index,
                crate::control::Reaction::new(source, def, &def.default),
            );
            assert_eq!(
                bank.reaction(index).is_none(),
                STILL.contains(&def.name.as_str()),
                "{} reacts unless it is kept still",
                def.name
            );
        }
        Ok(())
    }

    /// A stored value to the stage's number, or back.
    type Curve = fn(f32) -> f32;

    #[test]
    fn the_definitions_validate_and_names_are_distinct() -> Result<()> {
        let bank = bank()?;
        assert_eq!(
            bank.defs().len(),
            17,
            "the documented set and the palette's amount"
        );
        for name in [
            "Master",
            "Vert Mirror",
            "hor-mirror",
            "AUDIO_SPEED",
            "High Color",
        ] {
            assert!(bank.find(name).is_some(), "`{name}` should match");
        }
        Ok(())
    }

    #[test]
    fn the_names_used_before_d578_still_find_their_controls() -> Result<()> {
        let bank = bank()?;
        for (old, new) in ALIASES {
            assert!(bank.find(old).is_some(), "`{old}` is found");
            assert_eq!(bank.find(old), bank.find(new), "`{old}` reaches `{new}`");
        }
        assert_eq!(
            bank.find("Vertical Mirror"),
            bank.find("hor_mirror"),
            "an old name matches loosely too"
        );
        Ok(())
    }

    #[test]
    fn the_slots_match_the_names() -> Result<()> {
        let bank = bank()?;
        for (slot, name) in [
            (slot::MASTER, "master"),
            (slot::INVERT, "invert"),
            (slot::BRIGHTNESS, "brightness"),
            (slot::GAMMA, "gamma"),
            (slot::CONTRAST, "contrast"),
            (slot::HUE, "hue"),
            (slot::SATURATION, "saturation"),
            (slot::VERT_MIRROR, "vert_mirror"),
            (slot::HOR_MIRROR, "hor_mirror"),
            (slot::REACTIVITY, "reactivity"),
            (slot::AUDIO_SPEED, "audio_speed"),
            (slot::LIMIT_COLORS, "limit_colors"),
            (slot::LOW_COLOR, "low_color"),
            (slot::HIGH_COLOR, "high_color"),
            (slot::TRANSITION, "transition"),
            (slot::FIT_OR_FILL, "fit_or_fill"),
            (slot::PALETTE_AMOUNT, PALETTE_AMOUNT),
        ] {
            assert_eq!(bank.find(name), Some(slot), "`{name}` sits at slot {slot}");
        }
        Ok(())
    }

    #[test]
    fn a_fresh_bank_reads_as_the_neutral_values() -> Result<()> {
        let values = MetaValues::read(&bank()?);
        assert_eq!(
            values,
            MetaValues::default(),
            "defaults are the neutral set"
        );
        assert!(
            values.post_is_neutral(),
            "and the post stage has nothing to do"
        );
        Ok(())
    }

    #[test]
    fn every_curve_is_neutral_at_half_and_rises() {
        let curves: [(&str, Curve, f32); 6] = [
            ("brightness", curve::brightness, 1.0),
            ("contrast", curve::contrast, 1.0),
            ("gamma", curve::gamma, 1.0),
            ("hue", curve::hue, 0.0),
            ("saturation", curve::saturation, 1.0),
            ("gain", curve::gain, 1.0),
        ];
        for (name, f, neutral) in curves {
            assert_eq!(f(0.5), neutral, "{name} is neutral at 0.5");
            let samples: Vec<f32> = (0..=20).map(|i| f(i as f32 / 20.0)).collect();
            // Saturation is flat (grey) below a stored 0.18; the rest rise
            // strictly.
            assert!(
                samples
                    .windows(2)
                    .all(|w| w[1] > w[0] || (w[1] == 0.0 && w[0] == 0.0)),
                "{name} rises: {samples:?}"
            );
        }
        assert_eq!(curve::brightness(0.0), 0.0, "brightness 0 is black");
        assert_eq!(curve::contrast(1.0), 4.0, "contrast squares above 1");
        assert_eq!(curve::gamma(1.0), 3.0, "gamma stretches above 1");
        assert_eq!(curve::gamma(0.25), 0.5, "gamma is linear below 1");
        assert_eq!(curve::hue(0.75), 0.5, "a shown 1.5 is half a turn (R21)");
        assert_eq!(curve::saturation(0.0), 0.0, "saturation 0 is grey");
        assert_eq!(curve::brightness(f32::NAN), 1.0, "NaN reads as neutral");
    }

    #[test]
    fn every_inverse_undoes_its_curve() {
        let pairs: [(&str, Curve, Curve); 6] = [
            ("brightness", curve::brightness, curve::brightness_inverse),
            ("contrast", curve::contrast, curve::contrast_inverse),
            ("gamma", curve::gamma, curve::gamma_inverse),
            ("hue", curve::hue, curve::hue_inverse),
            ("saturation", curve::saturation, curve::saturation_inverse),
            ("gain", curve::gain, curve::gain_inverse),
        ];
        for (name, forward, inverse) in pairs {
            // From 0.2 up, past saturation's grey stretch.
            for i in 4..20 {
                let n = i as f32 / 20.0;
                let back = inverse(forward(n));
                assert!(near(back, n), "{name}: {n} came back as {back}");
            }
        }
    }

    #[test]
    fn an_old_preset_value_becomes_todays_name_and_stored_value() {
        let convert = |name: &str, value: f32| from_format_1(name, &[value]);
        let first = |name: &str, value: f32| convert(name, value).1.first().copied();

        assert_eq!(
            convert("brightness", 0.0),
            ("brightness".to_string(), vec![0.5]),
            "the old neutral is the new neutral"
        );
        let checks: [(&str, f32, Curve, f32, &str); 9] = [
            (
                "brightness",
                0.5,
                curve::brightness,
                1.5,
                "an added half is 1.5x",
            ),
            (
                "contrast",
                1.0,
                curve::contrast,
                1.0,
                "contrast 1 is neutral",
            ),
            ("contrast", 2.0, curve::contrast, 2.0, "contrast 2 stays 2"),
            ("gamma", 2.0, curve::gamma, 2.0, "gamma 2 stays 2"),
            ("hue", 0.25, curve::hue, 0.25, "a quarter turn stays"),
            (
                "hue",
                0.75,
                curve::hue,
                0.75,
                "three quarters stays three quarters",
            ),
            ("saturation", 0.0, curve::saturation, 0.0, "grey stays grey"),
            (
                "saturation",
                1.5,
                curve::saturation,
                1.5,
                "the factor is kept",
            ),
            (
                "audio_speed",
                2.0,
                curve::gain,
                2.0,
                "twice as fast is the top",
            ),
        ];
        for (name, old, forward, expected, why) in checks {
            let stored = first(name, old).unwrap_or(f32::NAN);
            let effect = forward(stored);
            assert!(near(effect, expected), "{name} {old}: {why}, got {effect}");
        }
        assert_eq!(
            from_format_1("limit_low", &[0.2, 0.0, 0.4]),
            ("low_color".to_string(), vec![0.2, 0.0, 0.4]),
            "renamed, and a colour keeps its value"
        );
        assert_eq!(
            convert("Horizontal Mirror", 1.0).0,
            "vert_mirror",
            "the same picture, Synesthesia's name"
        );
        assert_eq!(
            convert("master", 0.25),
            ("master".to_string(), vec![0.25]),
            "master is unchanged"
        );
    }

    #[test]
    fn a_written_value_is_read_through_its_curve_and_ends_neutrality() -> Result<()> {
        let mut bank = bank()?;
        set(&mut bank, "hue", &[0.625])?;
        set(&mut bank, "hor_mirror", &[1.0])?;
        set(&mut bank, "master", &[0.5])?;
        bank.tick(1.0);
        let values = MetaValues::read(&bank);
        assert_eq!(values.hue, 0.25, "a quarter turn");
        assert!(values.hor_mirror, "mirror toggled on");
        assert!(!values.vert_mirror, "the other mirror is untouched");
        assert_eq!(values.master, 0.5, "master");
        assert!(!values.post_is_neutral(), "something changed");
        Ok(())
    }

    #[test]
    fn a_new_bank_carries_what_it_has_not_set_itself() -> Result<()> {
        let mut live = bank()?;
        set(&mut live, "master", &[0.0])?;
        set(&mut live, "hue", &[0.8])?;
        set(&mut live, "saturation", &[0.9])?;
        live.tick(1.0);

        let mut incoming = bank()?;
        // The incoming scene's preset or cue asked for its own saturation.
        set(&mut incoming, "saturation", &[0.2])?;
        let taken = incoming.carry_unchanged_from(&live);
        incoming.tick(1.0 / 60.0);
        let values = MetaValues::read(&incoming);
        assert_eq!(taken, 2, "master and hue");
        assert_eq!(values.master, 0.0, "a faded-out master stays out");
        assert!(near(values.hue, 0.6), "the operator's hue carries");
        assert_eq!(
            values.saturation,
            curve::saturation(0.2),
            "what the new scene set wins"
        );
        Ok(())
    }

    #[test]
    fn limit_colors_reads_its_two_colours_and_only_counts_when_on() -> Result<()> {
        let mut bank = bank()?;
        set(&mut bank, "Low Color", &[0.2, 0.0, 0.4])?;
        bank.tick(1.0);
        let values = MetaValues::read(&bank);
        assert_eq!(values.low_color, [0.2, 0.0, 0.4], "the colour is read");
        assert!(
            values.post_is_neutral(),
            "a colour alone changes nothing while the toggle is off"
        );
        set(&mut bank, "limit colors", &[1.0])?;
        bank.tick(1.0);
        assert!(!MetaValues::read(&bank).post_is_neutral(), "on is a change");
        Ok(())
    }

    #[test]
    fn a_palette_counts_only_while_one_is_chosen_and_its_amount_shows() -> Result<()> {
        let ramp = Ramp::new(&[[10, 20, 30], [200, 100, 50]]);
        let mut bank = bank()?;
        assert!(
            MetaValues::read(&bank).post_is_neutral(),
            "an amount of 1 with no palette draws nothing"
        );
        let chosen = MetaValues::read(&bank).with_palette(ramp);
        assert!(!chosen.post_is_neutral(), "a palette is a change");
        assert_eq!(
            chosen.drawn_palette(),
            ramp.map(|ramp| (ramp, 1.0)),
            "all the way by default"
        );
        set(&mut bank, "Palette Amount", &[0.0])?;
        bank.tick(1.0);
        assert!(
            MetaValues::read(&bank).with_palette(ramp).post_is_neutral(),
            "at 0 the pass is skipped, palette and all"
        );
        Ok(())
    }

    #[test]
    fn a_tiny_slip_and_the_audio_gains_are_neutral() {
        let neutral = MetaValues::default();
        let slip = MetaValues {
            gamma: 1.00001,
            ..neutral
        };
        let audio = MetaValues {
            reactivity: 2.0,
            audio_speed: 0.0,
            ..neutral
        };
        let half_turn = MetaValues {
            hue: 0.5,
            ..neutral
        };
        let whole_turn = MetaValues {
            hue: -1.0,
            ..neutral
        };
        assert!(whole_turn.post_is_neutral(), "a whole turn is no change");
        assert!(slip.post_is_neutral(), "below one 8-bit step");
        assert!(audio.post_is_neutral(), "audio gains are not pixels");
        assert!(!half_turn.post_is_neutral(), "half a turn is a change");
    }

    #[test]
    fn the_transition_button_reads_pressed_for_one_tick_and_fill_is_the_default() -> Result<()> {
        let mut bank = bank()?;
        assert!(MetaValues::read(&bank).fit_or_fill, "fill by default");
        let transition = bank
            .find("Transition")
            .ok_or_else(|| anyhow!("transition"))?;
        bank.press(transition);
        bank.tick(1.0 / 60.0);
        let pressed = MetaValues::read(&bank);
        assert!(pressed.transition, "pressed on the tick after the press");
        assert!(pressed.post_is_neutral(), "a button press draws nothing");
        bank.tick(1.0 / 60.0);
        assert!(!MetaValues::read(&bank).transition, "and only that tick");
        set(&mut bank, "Fit or Fill", &[0.0])?;
        bank.tick(1.0);
        assert!(!MetaValues::read(&bank).fit_or_fill, "fit");
        Ok(())
    }

    #[test]
    fn every_control_starts_neutral() -> Result<()> {
        let bank = bank()?;
        let output = |name: &str| -> Result<f32> {
            let index = bank.find(name).ok_or_else(|| anyhow!("no `{name}`"))?;
            Ok(bank.output(index).map_or(f32::NAN, |values| values[0]))
        };
        assert_eq!(output("master")?, 1.0, "master is fully open");
        assert_eq!(
            output("brightness")?,
            0.5,
            "brightness stored at its middle"
        );
        assert_eq!(output("invert")?, 0.0, "not inverted");
        assert_eq!(output("gamma")?, 0.5, "gamma stored at its middle");
        Ok(())
    }

    #[test]
    fn an_old_value_that_is_not_one_finite_number_is_left_for_the_preset_to_report() {
        // An empty list became contrast 0 (a grey picture) and reactivity 0,
        // an infinite gamma became gamma 0, and extra components went
        // unreported: the conversion invented values apply would refuse.
        for (name, values) in [
            ("contrast", vec![]),
            ("reactivity", vec![]),
            ("gamma", vec![f32::INFINITY]),
            ("saturation", vec![f32::NEG_INFINITY]),
            ("brightness", vec![0.25, 0.5]),
        ] {
            let (renamed, converted) = from_format_1(name, &values);
            assert_eq!(renamed, name, "{name}: the name is kept");
            assert!(
                converted.len() == values.len()
                    && converted
                        .iter()
                        .zip(&values)
                        .all(|(a, b)| a.to_bits() == b.to_bits()),
                "{name}: {values:?} comes back as it came, not {converted:?}"
            );
        }
    }
}

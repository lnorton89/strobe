// ============================================================================
// Module:       strobe_scene::control::kind
// Description:  The control TYPE string, tokenised: seven base types and the
//               smooth / speed / counter modifiers each one accepts.
//
// Dependencies: crate::error
// ============================================================================

//! Control types.
//!
//! A `TYPE` is a base word followed by modifiers: `"slider"`, `"slider
//! smooth"`, `"bang counter smooth"`. The tokenizer is strict about the
//! words — an unknown one is an error naming the control, not a slider by
//! default — and strict about combinations (`toggle speed` means nothing).
//! It is lenient about spacing and case, because those carry no meaning.

use crate::error::SceneError;

/// How a continuous control's output follows its input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Output is the input.
    Plain,
    /// Output eases toward the input.
    Smooth,
    /// Output integrates the input: the control sets a rate per second.
    Speed,
    /// `traveler`: like [`Self::Speed`], but the rate itself eases toward
    /// the control with `PARAMS`, so a change of speed accelerates rather
    /// than jumps (D197). Synesthesia's editor lists it; its docs do not.
    Traveler,
}

/// What a bang does on a press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bang {
    /// `MAX` for one frame, then `MIN`.
    Plain,
    /// A brief rise-and-fall envelope.
    Smooth,
    /// Counts presses.
    Counter,
    /// Counts presses, easing between counts.
    CounterSmooth,
}

/// A control's base type and modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    /// A float slider.
    Slider(Mode),
    /// A float knob; behaves as a slider.
    Knob(Mode),
    /// Switches between `MIN` and `MAX`.
    Toggle {
        /// Ease between the two.
        smooth: bool,
    },
    /// A momentary trigger.
    Bang(Bang),
    /// A `vec2` pad.
    Xy(Mode),
    /// A `vec3` RGB colour.
    Color {
        /// Ease between colours.
        smooth: bool,
    },
    /// A choice from a list of labelled values.
    Dropdown {
        /// Ease between values.
        smooth: bool,
    },
}

impl ControlKind {
    /// Parses a `TYPE` string for the control called `name`.
    pub fn parse(name: &str, ty: &str) -> Result<Self, SceneError> {
        let lower = ty.to_ascii_lowercase();
        let mut words = lower.split_whitespace();
        let unknown = || SceneError::UnknownControlType {
            name: name.to_string(),
            ty: ty.to_string(),
        };
        let base = words.next().ok_or_else(unknown)?;
        let mut smooth = false;
        let mut speed = false;
        let mut traveler = false;
        let mut counter = false;
        for word in words {
            match word {
                "smooth" => smooth = true,
                "speed" => speed = true,
                "traveler" => traveler = true,
                "counter" => counter = true,
                _ => return Err(unknown()),
            }
        }
        let invalid = |modifier: &str| SceneError::InvalidModifier {
            name: name.to_string(),
            base: base.to_string(),
            modifier: modifier.to_string(),
        };
        let mode = || match (smooth, speed, traveler) {
            (false, false, true) => Ok(Mode::Traveler),
            (_, true, true) | (true, false, true) => Err(invalid("traveler")),
            (true, true, false) => Err(invalid("speed")),
            (false, true, false) => Ok(Mode::Speed),
            (true, false, false) => Ok(Mode::Smooth),
            (false, false, false) => Ok(Mode::Plain),
        };

        if counter && base != "bang" {
            return Err(invalid("counter"));
        }
        let no_speed = |kind: Self| {
            if speed {
                Err(invalid("speed"))
            } else if traveler {
                Err(invalid("traveler"))
            } else {
                Ok(kind)
            }
        };
        match base {
            "slider" => Ok(Self::Slider(mode()?)),
            "knob" => Ok(Self::Knob(mode()?)),
            "xy" => Ok(Self::Xy(mode()?)),
            "toggle" => no_speed(Self::Toggle { smooth }),
            "color" => no_speed(Self::Color { smooth }),
            "dropdown" => no_speed(Self::Dropdown { smooth }),
            "bang" => no_speed(Self::Bang(match (counter, smooth) {
                (false, false) => Bang::Plain,
                (false, true) => Bang::Smooth,
                (true, false) => Bang::Counter,
                (true, true) => Bang::CounterSmooth,
            })),
            _ => Err(unknown()),
        }
    }

    /// The `TYPE` string [`Self::parse`] reads back as this kind.
    pub fn type_text(self) -> &'static str {
        match self {
            Self::Slider(Mode::Plain) => "slider",
            Self::Slider(Mode::Smooth) => "slider smooth",
            Self::Slider(Mode::Speed) => "slider speed",
            Self::Slider(Mode::Traveler) => "slider traveler",
            Self::Knob(Mode::Plain) => "knob",
            Self::Knob(Mode::Smooth) => "knob smooth",
            Self::Knob(Mode::Speed) => "knob speed",
            Self::Knob(Mode::Traveler) => "knob traveler",
            Self::Xy(Mode::Plain) => "xy",
            Self::Xy(Mode::Smooth) => "xy smooth",
            Self::Xy(Mode::Speed) => "xy speed",
            Self::Xy(Mode::Traveler) => "xy traveler",
            Self::Toggle { smooth: false } => "toggle",
            Self::Toggle { smooth: true } => "toggle smooth",
            Self::Color { smooth: false } => "color",
            Self::Color { smooth: true } => "color smooth",
            Self::Dropdown { smooth: false } => "dropdown",
            Self::Dropdown { smooth: true } => "dropdown smooth",
            Self::Bang(Bang::Plain) => "bang",
            Self::Bang(Bang::Smooth) => "bang smooth",
            Self::Bang(Bang::Counter) => "bang counter",
            Self::Bang(Bang::CounterSmooth) => "bang counter smooth",
        }
    }

    /// How many float components the control's uniform has.
    pub fn dimensions(self) -> usize {
        match self {
            Self::Xy(_) => 2,
            Self::Color { .. } => 3,
            Self::Slider(_)
            | Self::Knob(_)
            | Self::Toggle { .. }
            | Self::Bang(_)
            | Self::Dropdown { .. } => 1,
        }
    }

    /// The GLSL type of the control's uniform.
    pub fn glsl_type(self) -> &'static str {
        match self.dimensions() {
            2 => "vec2",
            3 => "vec3",
            _ => "float",
        }
    }

    /// Whether the output eases toward its target.
    pub fn is_smooth(self) -> bool {
        match self {
            Self::Slider(mode) | Self::Knob(mode) | Self::Xy(mode) => mode == Mode::Smooth,
            Self::Toggle { smooth } | Self::Color { smooth } | Self::Dropdown { smooth } => smooth,
            Self::Bang(bang) => matches!(bang, Bang::Smooth | Bang::CounterSmooth),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn every_documented_type_parses() -> Result<()> {
        let cases = [
            ("slider", ControlKind::Slider(Mode::Plain)),
            ("slider smooth", ControlKind::Slider(Mode::Smooth)),
            ("slider speed", ControlKind::Slider(Mode::Speed)),
            ("knob", ControlKind::Knob(Mode::Plain)),
            ("knob smooth", ControlKind::Knob(Mode::Smooth)),
            ("knob speed", ControlKind::Knob(Mode::Speed)),
            ("toggle", ControlKind::Toggle { smooth: false }),
            ("toggle smooth", ControlKind::Toggle { smooth: true }),
            ("bang", ControlKind::Bang(Bang::Plain)),
            ("bang smooth", ControlKind::Bang(Bang::Smooth)),
            ("bang counter", ControlKind::Bang(Bang::Counter)),
            (
                "bang counter smooth",
                ControlKind::Bang(Bang::CounterSmooth),
            ),
            ("xy", ControlKind::Xy(Mode::Plain)),
            ("xy smooth", ControlKind::Xy(Mode::Smooth)),
            ("xy speed", ControlKind::Xy(Mode::Speed)),
            ("color", ControlKind::Color { smooth: false }),
            ("color smooth", ControlKind::Color { smooth: true }),
            ("dropdown", ControlKind::Dropdown { smooth: false }),
            ("dropdown smooth", ControlKind::Dropdown { smooth: true }),
        ];
        for (ty, expected) in cases {
            assert_eq!(ControlKind::parse("c", ty)?, expected, "`{ty}`");
        }
        Ok(())
    }

    #[test]
    fn every_kind_writes_a_type_that_parses_back_to_it() -> Result<()> {
        let modes = [Mode::Plain, Mode::Smooth, Mode::Speed, Mode::Traveler];
        let bangs = [
            Bang::Plain,
            Bang::Smooth,
            Bang::Counter,
            Bang::CounterSmooth,
        ];
        let mut kinds = Vec::new();
        for mode in modes {
            kinds.extend([
                ControlKind::Slider(mode),
                ControlKind::Knob(mode),
                ControlKind::Xy(mode),
            ]);
        }
        for smooth in [false, true] {
            kinds.extend([
                ControlKind::Toggle { smooth },
                ControlKind::Color { smooth },
                ControlKind::Dropdown { smooth },
            ]);
        }
        kinds.extend(bangs.map(ControlKind::Bang));
        for kind in kinds {
            assert_eq!(
                ControlKind::parse("c", kind.type_text())?,
                kind,
                "`{}`",
                kind.type_text()
            );
        }
        Ok(())
    }

    #[test]
    fn case_and_spacing_carry_no_meaning() -> Result<()> {
        assert_eq!(
            ControlKind::parse("c", "  Slider   SMOOTH ")?,
            ControlKind::Slider(Mode::Smooth),
            "case and extra spaces are tolerated"
        );
        Ok(())
    }

    #[test]
    fn unknown_words_and_meaningless_combinations_are_rejected() {
        for ty in [
            "",
            "slidr",
            "slider fast",
            "toggle speed",
            "slider counter",
            "xy smooth speed",
        ] {
            assert!(
                ControlKind::parse("c", ty).is_err(),
                "`{ty}` should not parse"
            );
        }
    }

    #[test]
    fn uniform_types_follow_dimensions() -> Result<()> {
        assert_eq!(ControlKind::parse("c", "xy")?.glsl_type(), "vec2", "xy");
        assert_eq!(
            ControlKind::parse("c", "color")?.glsl_type(),
            "vec3",
            "color"
        );
        assert_eq!(
            ControlKind::parse("c", "dropdown")?.glsl_type(),
            "float",
            "dropdown"
        );
        Ok(())
    }

    #[test]
    fn smooth_with_traveler_names_the_modifiers_it_has() -> Result<()> {
        // `slider smooth traveler` was refused for a `speed` it does not
        // have.
        let error = ControlKind::parse("t", "slider smooth traveler")
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(
            error.contains("`traveler`") && !error.contains("speed"),
            "the message names what was written: {error}"
        );
        Ok(())
    }
}

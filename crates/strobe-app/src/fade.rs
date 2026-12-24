// ============================================================================
// Module:       strobe_app::fade
// Description:  Fades by hand (U-18): how a hand-loaded scene replaces the
//               playing one, and the ramp that takes the output to black and
//               back.
//
// Dependencies: strobe-scene (MetaValues), strobe-gfx (Blend)
// ============================================================================

//! Fades by hand.
//!
//! A playlist fades between cues with its clock and the compositor
//! (D152). A scene chosen by hand used to cut, and blackout cleared the
//! window at once (D181). Two settings change that, and both default to
//! what it always did:
//!
//! - **Manual change** ([`ManualChange`], with a length in seconds): a hand
//!   load keeps the old scene rendering while the new one comes in, through
//!   the compositor's own blends.
//! - **Blackout fade** (a length in seconds, 0 for a cut): [`Ramp`] moves a
//!   level between 0 (live) and 1 (dark) at the rate the length gives, and
//!   [`dimmed`] turns the level into the master the output's post stage
//!   draws with, so a half-faded frame is the scene at half brightness.

use strobe_gfx::Blend;
use strobe_scene::meta::MetaValues;

/// The shortest and longest a fade can be set to, in seconds.
pub const MIN_SECONDS: f32 = 0.5;

/// The longest a fade can be set to, in seconds.
pub const MAX_SECONDS: f32 = 4.0;

/// The longest the blackout fade can be set to, in seconds.
pub const MAX_BLACKOUT_SECONDS: f32 = 5.0;

/// The length a mapped fade command uses when the setting is a cut, so
/// that "fade to black" does something.
pub const COMMAND_SECONDS: f32 = 2.0;

/// How a hand-loaded scene replaces the playing one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ManualChange {
    /// Replace it at once (the long-standing behaviour).
    #[default]
    Cut,
    /// Dissolve from the old scene to the new one.
    Crossfade,
    /// Fade the old scene to black, then the new one in.
    FadeThroughBlack,
}

impl ManualChange {
    /// Every choice, in the order the setting lists them.
    pub const ALL: [Self; 3] = [Self::Cut, Self::Crossfade, Self::FadeThroughBlack];

    /// The key it is saved under.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Cut => "cut",
            Self::Crossfade => "crossfade",
            Self::FadeThroughBlack => "fade-through-black",
        }
    }

    /// The choice saved under `key`.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.key() == key)
    }

    /// What the setting calls it.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cut => "Cut",
            Self::Crossfade => "Crossfade",
            Self::FadeThroughBlack => "Fade through black",
        }
    }

    /// The compositor's blend for it; `None` for a cut.
    pub const fn blend(self) -> Option<Blend> {
        match self {
            Self::Cut => None,
            Self::Crossfade => Some(Blend::Crossfade),
            Self::FadeThroughBlack => Some(Blend::FadeThroughBlack),
        }
    }
}

/// A fade length clamped to what the setting offers; a number that is not
/// one is the shortest.
pub fn clean_seconds(seconds: f32) -> f32 {
    if seconds.is_finite() {
        seconds.clamp(MIN_SECONDS, MAX_SECONDS)
    } else {
        MIN_SECONDS
    }
}

/// The blackout fade length clamped to its range; 0 stays a cut.
pub fn clean_blackout_seconds(seconds: f32) -> f32 {
    if seconds.is_finite() {
        seconds.clamp(0.0, MAX_BLACKOUT_SECONDS)
    } else {
        0.0
    }
}

/// How far along a fade of `seconds` is after `elapsed`, 0 to 1. A fade of
/// no length is done.
pub fn progress(elapsed: f32, seconds: f32) -> f32 {
    if seconds <= f32::EPSILON || !elapsed.is_finite() {
        1.0
    } else {
        (elapsed / seconds).clamp(0.0, 1.0)
    }
}

/// How much of the picture is the incoming scene's at `progress`, for what is
/// drawn on the mix and belongs to one of the two (D1345). Through black it
/// is the old scene's until the black and the new one's after it.
pub fn share(blend: Blend, progress: f32) -> f32 {
    let [old, new] = strobe_gfx::weights(blend, progress);
    if old + new > 0.0 {
        new / (old + new)
    } else {
        1.0
    }
}

/// The output's black level: 0 live, 1 dark.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Ramp {
    level: f32,
}

impl Ramp {
    /// A ramp that starts at `level` (1 for a run begun in blackout).
    pub const fn at(level: f32) -> Self {
        Self { level }
    }

    /// The level now.
    pub const fn level(self) -> f32 {
        self.level
    }

    /// Whether the picture is hidden entirely.
    pub fn is_dark(self) -> bool {
        self.level >= 1.0
    }

    /// Whether the picture is dimmed at all.
    pub fn is_dimmed(self) -> bool {
        self.level > 0.0
    }

    /// Moves toward dark when `on`, toward live when not, over `seconds`
    /// for the whole way, and returns the new level. A length of 0 jumps.
    pub fn step(&mut self, on: bool, dt: f32, seconds: f32) -> f32 {
        let target = if on { 1.0 } else { 0.0 };
        if seconds <= f32::EPSILON || !dt.is_finite() {
            self.level = target;
        } else {
            let step = dt.max(0.0) / seconds;
            self.level = if on {
                (self.level + step).min(1.0)
            } else {
                (self.level - step).max(0.0)
            };
        }
        self.level
    }
}

/// `values` with the master scaled for a blackout at `level`: the scene at
/// `1 - level` of its brightness.
pub fn dimmed(values: &MetaValues, level: f32) -> MetaValues {
    let mut out = *values;
    out.master = values.master.clamp(0.0, 1.0) * (1.0 - level.clamp(0.0, 1.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn a_blackout_of_two_seconds_takes_two_seconds_each_way() -> Result<()> {
        let mut ramp = Ramp::default();
        for _ in 0..60 {
            ramp.step(true, 1.0 / 60.0, 2.0);
        }
        assert!(
            (ramp.level() - 0.5).abs() < 1e-4,
            "one second in is half dark: {}",
            ramp.level()
        );
        for _ in 0..60 {
            ramp.step(true, 1.0 / 60.0, 2.0);
        }
        assert!(
            ramp.level() > 0.999,
            "two seconds in is dark: {}",
            ramp.level()
        );
        ramp.step(true, 1.0, 2.0);
        assert_eq!(ramp.level(), 1.0, "it stays at dark");
        for _ in 0..30 {
            ramp.step(false, 1.0 / 60.0, 2.0);
        }
        assert!(
            (ramp.level() - 0.75).abs() < 1e-4,
            "and comes back at the same rate: {}",
            ramp.level()
        );
        Ok(())
    }

    #[test]
    fn no_length_is_the_old_cut() -> Result<()> {
        let mut ramp = Ramp::default();
        assert_eq!(ramp.step(true, 0.016, 0.0), 1.0, "dark at once");
        assert_eq!(ramp.step(false, 0.016, 0.0), 0.0, "live at once");
        assert!(!ramp.is_dimmed(), "nothing is dimmed after a cut");
        Ok(())
    }

    #[test]
    fn a_half_dark_frame_is_the_scene_at_half_master() -> Result<()> {
        let values = MetaValues {
            master: 0.8,
            ..MetaValues::default()
        };
        assert!((dimmed(&values, 0.5).master - 0.4).abs() < 1e-6, "half");
        assert_eq!(dimmed(&values, 1.0).master, 0.0, "dark is black");
        assert_eq!(dimmed(&values, 0.0).master, 0.8, "live is untouched");
        Ok(())
    }

    #[test]
    fn the_manual_change_round_trips_its_key_and_a_cut_has_no_blend() -> Result<()> {
        for choice in ManualChange::ALL {
            assert_eq!(
                ManualChange::from_key(choice.key()),
                Some(choice),
                "{choice:?} reads back"
            );
        }
        assert_eq!(ManualChange::from_key("wipe"), None, "an unknown key");
        assert!(ManualChange::Cut.blend().is_none(), "a cut has no blend");
        assert!(
            ManualChange::Crossfade.blend().is_some(),
            "a crossfade does"
        );
        Ok(())
    }

    #[test]
    fn lengths_are_kept_in_range_and_progress_ends_at_one() -> Result<()> {
        assert_eq!(clean_seconds(0.0), MIN_SECONDS, "too short");
        assert_eq!(clean_seconds(99.0), MAX_SECONDS, "too long");
        assert_eq!(clean_seconds(f32::NAN), MIN_SECONDS, "not a number");
        assert_eq!(clean_blackout_seconds(-1.0), 0.0, "a cut is the floor");
        assert_eq!(progress(1.0, 2.0), 0.5, "halfway");
        assert_eq!(progress(5.0, 2.0), 1.0, "done");
        assert_eq!(progress(0.1, 0.0), 1.0, "no length is done");
        Ok(())
    }
}

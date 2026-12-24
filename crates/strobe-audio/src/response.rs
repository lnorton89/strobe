// ============================================================================
// Module:       strobe_audio::response
// Description:  How the analyser answers what it hears, as the operator set
//               it: room noise, band balance, rise and fall, and how much
//               quieter a quiet part reads.
//
// Dependencies: crate::bands
// ============================================================================

//! The operator's settings for levels and hits (D1230).
//!
//! [`Response::default`] is what the numbers in `analyzer` were tuned to,
//! and what a run without settings hears. Every value is kept in its range
//! by [`Response::clamped`], since they come from a file a person may edit.

use crate::bands::BAND_COUNT;
use std::ops::RangeInclusive;

/// How a bare room is told from music (D1227).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RoomNoise {
    /// Steady noise is not music: no level, hit or beat comes of it.
    #[default]
    Ignored,
    /// The same, and music must also stand out more: for a noisy venue.
    IgnoredMore,
    /// Whatever arrives is sound, noise too.
    Heard,
}

impl RoomNoise {
    /// All, in the order Settings lists them.
    pub const ALL: [Self; 3] = [Self::Ignored, Self::IgnoredMore, Self::Heard];

    /// The name saved in the settings.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Ignored => "ignored",
            Self::IgnoredMore => "ignored-more",
            Self::Heard => "heard",
        }
    }

    /// The inverse of [`Self::key`].
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|room| room.key() == key)
    }

    /// What Settings calls it.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ignored => "Ignore",
            Self::IgnoredMore => "Ignore more",
            Self::Heard => "React to it",
        }
    }
}

/// The operator's settings for levels and hits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Response {
    /// What a bare room does.
    pub room: RoomNoise,
    /// Gain on each band's level and hits, bass first.
    pub bands: [f32; BAND_COUNT],
    /// Seconds a level takes to rise (a time constant).
    pub rise: f32,
    /// Seconds a level takes to fall.
    pub fall: f32,
    /// Seconds a hit takes to fade.
    pub hit_fade: f32,
    /// How much quieter a quiet part of a song reads: 0 evens the parts out
    /// within ten seconds, 1 remembers how loud the song has been (D1228).
    pub contrast: f32,
}

impl Response {
    /// The range of [`Self::bands`].
    pub const GAIN: RangeInclusive<f32> = 0.0..=2.0;
    /// The range of [`Self::rise`].
    pub const RISE: RangeInclusive<f32> = 0.0..=0.5;
    /// The range of [`Self::fall`].
    pub const FALL: RangeInclusive<f32> = 0.02..=2.0;
    /// The range of [`Self::hit_fade`].
    pub const HIT_FADE: RangeInclusive<f32> = 0.02..=1.0;

    /// Every value in its range; one that is no number is the default.
    #[must_use]
    pub fn clamped(self) -> Self {
        let plain = Self::default();
        let within = |value: f32, range: RangeInclusive<f32>, plain: f32| {
            if value.is_finite() {
                value.clamp(*range.start(), *range.end())
            } else {
                plain
            }
        };
        Self {
            room: self.room,
            bands: self.bands.map(|gain| within(gain, Self::GAIN, 1.0)),
            rise: within(self.rise, Self::RISE, plain.rise),
            fall: within(self.fall, Self::FALL, plain.fall),
            hit_fade: within(self.hit_fade, Self::HIT_FADE, plain.hit_fade),
            contrast: within(self.contrast, 0.0..=1.0, plain.contrast),
        }
    }
}

impl Default for Response {
    /// Quick enough to show a kick, and slow enough not to flicker.
    fn default() -> Self {
        Self {
            room: RoomNoise::Ignored,
            bands: [1.0; BAND_COUNT],
            rise: 0.03,
            fall: 0.2,
            hit_fade: 0.1,
            contrast: 1.0,
        }
    }
}

/// How readily something is called: a drop, a breakdown, a new song.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sensitivity {
    /// Only what is plain.
    Low,
    /// What the thresholds were tuned to.
    #[default]
    Normal,
    /// Smaller changes too.
    High,
}

impl Sensitivity {
    /// All, in the order Settings lists them.
    pub const ALL: [Self; 3] = [Self::Low, Self::Normal, Self::High];

    /// The name saved in the settings.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Normal => "normal",
            Self::High => "high",
        }
    }

    /// The inverse of [`Self::key`].
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.key() == key)
    }

    /// What Settings calls it.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "Only big ones",
            Self::Normal => "Normal",
            Self::High => "Small ones too",
        }
    }

    /// `low`, `normal` or `high`, by the level.
    pub(crate) const fn pick(self, low: f32, normal: f32, high: f32) -> f32 {
        match self {
            Self::Low => low,
            Self::Normal => normal,
            Self::High => high,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_from_a_file_are_kept_in_range() {
        let wild = Response {
            room: RoomNoise::Heard,
            bands: [-1.0, 9.0, f32::NAN, 0.5],
            rise: -1.0,
            fall: 0.0,
            hit_fade: f32::INFINITY,
            contrast: 3.0,
        };
        let kept = wild.clamped();
        assert_eq!(kept.bands, [0.0, 2.0, 1.0, 0.5], "gains");
        assert_eq!(
            (kept.rise, kept.fall, kept.hit_fade, kept.contrast),
            (0.0, 0.02, 0.1, 1.0),
            "times and contrast"
        );
        assert_eq!(Response::default().clamped(), Response::default());
    }

    #[test]
    fn every_choice_is_saved_and_read_back() {
        for room in RoomNoise::ALL {
            assert_eq!(RoomNoise::from_key(room.key()), Some(room), "{room:?}");
        }
        for level in Sensitivity::ALL {
            assert_eq!(Sensitivity::from_key(level.key()), Some(level), "{level:?}");
        }
    }
}

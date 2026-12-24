// ============================================================================
// Module:       strobe_audio::room
// Description:  Tells an empty room from music by how much the spectrum's
//               level moves, so a microphone's noise is not amplified into
//               levels and beats.
//
// Dependencies: crate::smoothing
// ============================================================================

//! Is anything playing? (D1227)
//!
//! Levels and hits are measured against the loudest thing heard lately, so
//! a quiet track fills the range. So did an empty room: a microphone hears
//! noise at -60 to -40 dBFS, over any threshold that lets a quiet input
//! through, and that noise read as a level of 0.8 with about 190 beats a
//! minute.
//!
//! Loudness does not tell the two apart, but movement does. The level of
//! each band in decibels, averaged over all of them, hardly moves for noise
//! whatever its loudness or colour: its deviation over a second is a fact
//! of the window's statistics, 0.7 to 1.05 dB here. Music moves it by 3 to
//! 16 dB, and still by 1.6 dB when it is only 5 dB over the noise.
//!
//! Music may also stand still: a held chord moves less than noise does. A
//! steady tone counts when it is louder than a hum, and anything counts when
//! it is loud.

use crate::response::RoomNoise;
use crate::smoothing::blend;

/// Time constant of the average and the deviation, in seconds: a bar's
/// worth of beats, and an answer in a fraction of one.
const MOVE_TAU: f32 = 1.0;

/// Movement, in decibels, that opens the ear: over noise's highest.
const OPEN_DB: f32 = 1.35;
/// Movement under which it closes again.
const CLOSE_DB: f32 = 1.2;

/// Movement under which the sound is steadier than noise can be: a tone.
const TONE_DB: f32 = 0.45;
/// RMS from which a tone is a sound and not mains hum (about -40 dBFS).
const TONE_RMS: f32 = 1.0e-2;

/// How much more music must move when the room is ignored more.
const STRICTER: f32 = 2.0;

/// RMS from which anything is a sound (about -30 dBFS): a noise riser on a
/// line input, and no microphone's idle hiss.
const LOUD_RMS: f32 = 3.0e-2;

/// Seconds after which the deviation says something: it starts at nothing,
/// which is also what a tone reads.
const KNOWN_AFTER: f32 = 2.0;

/// Decibels a band is not measured below, so digital silence is a number.
const FLOOR: f32 = 1.0e-6;

/// Hears whether anything is playing.
#[derive(Debug, Clone, Default)]
pub(crate) struct Room {
    /// The average level in decibels, and the average RMS, once one was
    /// heard. Averages, since noise has peaks well over its own loudness.
    mean: Option<(f32, f32)>,
    /// The mean square deviation from it.
    variance: f32,
    /// Seconds heard, up to [`KNOWN_AFTER`].
    heard: f32,
    /// Whether something is playing.
    open: bool,
}

impl Room {
    /// Takes one hop of `dt` seconds: the level of each band, and the whole
    /// signal's RMS. Returns whether something is playing. No allocation.
    pub(crate) fn hear(
        &mut self,
        bands: impl Iterator<Item = f32>,
        rms: f32,
        dt: f32,
        noise: RoomNoise,
    ) -> bool {
        let (sum, count) = bands.fold((0.0, 0.0), |(sum, count), level| {
            (sum + 20.0 * level.max(FLOOR).log10(), count + 1.0)
        });
        let level = if count > 0.0 { sum / count } else { 0.0 };
        let step = blend(dt, MOVE_TAU);
        let (mean, loudness) = self.mean.get_or_insert((level, rms));
        let off = level - *mean;
        *mean += off * step;
        *loudness += (rms - *loudness) * step;
        let loudness = *loudness;
        self.variance += (off * off - self.variance) * step;
        let moved = self.variance.sqrt();
        self.heard = (self.heard + dt).min(KNOWN_AFTER);
        let known = self.heard >= KNOWN_AFTER;
        let stricter = match noise {
            RoomNoise::Ignored => 1.0,
            RoomNoise::IgnoredMore => STRICTER,
            RoomNoise::Heard => 0.0,
        };
        self.open = moved > stricter * if self.open { CLOSE_DB } else { OPEN_DB }
            || (known && moved < TONE_DB && loudness > TONE_RMS)
            || loudness > LOUD_RMS;
        self.open
    }
}

#[cfg(test)]
mod tests {
    use crate::analyzer::Analyzer;
    use crate::fixtures::{self, FPS, RATE};
    use crate::offline;
    use anyhow::{Context, Result};

    /// Pink noise of `rms`, as a room sounds to a microphone: white noise
    /// through a sum of one-pole filters (Paul Kellet's economy version).
    fn room(rms: f32, seconds: f32) -> Vec<f32> {
        let mut b = [0.0_f32; 3];
        let mut out: Vec<f32> = fixtures::noise(1.0, seconds, RATE)
            .into_iter()
            .map(|white| {
                b[0] = 0.99765 * b[0] + white * 0.099_046;
                b[1] = 0.963 * b[1] + white * 0.296_516_4;
                b[2] = 0.57 * b[2] + white * 1.052_691_3;
                b[0] + b[1] + b[2] + white * 0.1848
            })
            .collect();
        let was = (out.iter().map(|x| x * x).sum::<f32>() / out.len() as f32).sqrt();
        for x in &mut out {
            *x *= rms / was;
        }
        out
    }

    /// The largest `name` over the run, and whether anything played at the end.
    fn most(samples: &[f32], name: &str) -> Result<(f32, bool)> {
        let mut analyzer = Analyzer::new(RATE);
        let mut most = 0.0_f32;
        offline::run(&mut analyzer, samples, FPS, |_, frame| {
            most = most.max(frame.scalar(name).unwrap_or(f32::MAX));
        });
        Ok((most, analyzer.frame().playing))
    }

    #[test]
    fn an_empty_room_has_no_level_no_hits_and_no_beat_at_any_gain() -> Result<()> {
        for db in [-65.0_f32, -55.0, -45.0, -35.0] {
            let noise = room(10.0_f32.powf(db / 20.0), 20.0);
            for name in ["syn_Level", "syn_BassLevel", "syn_Hits", "syn_BeatTime"] {
                let (value, playing) = most(&noise, name)?;
                assert!(value < 0.02, "{name} is {value} in a room at {db} dBFS");
                assert!(!playing, "nothing plays in a room at {db} dBFS");
            }
        }
        Ok(())
    }

    #[test]
    fn quiet_music_over_the_room_is_heard_at_once_and_at_full_level() -> Result<()> {
        // 30 dB down: a kick at about -45 dBFS in a room at -65.
        let quiet: Vec<f32> = room(10.0_f32.powf(-65.0 / 20.0), 14.0)
            .into_iter()
            .enumerate()
            .zip(
                fixtures::kicks(120.0, 10.0, RATE)
                    .into_iter()
                    .map(Some)
                    .chain(std::iter::repeat(None)),
            )
            .map(|((_, noise), kick)| noise + 0.03 * kick.unwrap_or_default())
            .collect();
        let mut analyzer = Analyzer::new(RATE);
        let mut heard_at = None;
        let mut beats = 0.0;
        offline::run(&mut analyzer, &quiet, FPS, |time, frame| {
            if heard_at.is_none() && frame.scalar("syn_BassHits").unwrap_or_default() > 0.5 {
                heard_at = Some(time);
            }
            beats = frame.scalar("syn_BeatTime").unwrap_or_default();
        });
        let heard_at = heard_at.context("the kicks were never heard")?;
        assert!(
            heard_at < 0.5,
            "the first kick, at 0.2 s, is a hit: {heard_at}"
        );
        assert!(
            (18.0..=21.0).contains(&beats),
            "20 kicks are 20 beats: {beats}"
        );
        Ok(())
    }

    #[test]
    fn a_held_tone_is_music_and_mains_hum_is_not() -> Result<()> {
        let (level, playing) = most(&fixtures::tone(220.0, 0.05, 20.0, RATE), "syn_Level")?;
        assert!(
            playing && level > 0.9,
            "a held note fills the range: {level}"
        );
        let hum: Vec<f32> = fixtures::tone(50.0, 0.006, 20.0, RATE)
            .into_iter()
            .zip(room(0.001, 20.0))
            .map(|(hum, noise)| hum + noise)
            .collect();
        let (level, playing) = most(&hum, "syn_Level")?;
        assert!(
            !playing && level < 0.02,
            "hum at -47 dBFS is the room: {level}"
        );
        Ok(())
    }
}

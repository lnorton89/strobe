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
//! A room is not always empty: people talk and move, at -55 to -35 dBFS in a
//! microphone, and that moves the spectrum by 2.5 to 3.3 dB, as a quiet kick
//! drum does. What talk has not is a beat. So a sound that is not loud must
//! have had one lately. A computer's own output has no room in it, and
//! everything in it is meant to be heard.
//!
//! Music may also stand still: a held chord moves no more than the noise
//! around it does. What tells it apart is that its power stays at the same
//! frequencies, while noise of any colour deals its power out anew all the
//! time (D1341). A held tone counts when it is louder than a hum, and
//! anything counts when it is loud.

use crate::response::RoomNoise;
use crate::smoothing::{blend, decay};

/// Time constant of the average and the deviation, in seconds: a bar's
/// worth of beats, and an answer in a fraction of one.
const MOVE_TAU: f32 = 1.0;

/// The tempo confidence that makes a sound music, though it is not loud.
const SURE_BEAT: f32 = 0.6;
/// Seconds a beat is remembered once the sound is much quieter than the one
/// that had it: people talking after the music.
const BEAT_KEPT: f32 = 30.0;
/// How slowly that time passes while the sound is about as loud as it was: a
/// break of 64 bars at 128 BPM has 120 seconds with little beat in them.
const BREAK_PACE: f32 = 0.25;
/// The share of the loudness it had that is about as loud (-10 dB).
const AS_LOUD: f32 = 0.316;

/// Movement, in decibels, that opens the ear: over noise's highest.
const OPEN_DB: f32 = 1.35;
/// Movement under which it closes again.
const CLOSE_DB: f32 = 1.2;

/// How much of the power stays where it was, from which the sound is a held
/// tone: noise keeps about half, a tone nearly all.
const TONE_HELD: f32 = 0.8;
/// The same under which it is one no longer.
const TONE_LOST: f32 = 0.75;
/// RMS from which a tone is a sound and not mains hum (about -40 dBFS).
const TONE_RMS: f32 = 1.0e-2;

/// How much more music must move when the room is ignored more.
const STRICTER: f32 = 2.0;

/// RMS from which anything is a sound (about -30 dBFS): a noise riser on a
/// line input, and no microphone's idle hiss.
const LOUD_RMS: f32 = 3.0e-2;
/// The same when the room is ignored more (about -20 dBFS): a crowd.
const LOUDER_RMS: f32 = 0.1;

/// Decibels a band is not measured below, so digital silence is a number.
const FLOOR: f32 = 1.0e-6;

/// Hears whether anything is playing.
#[derive(Debug, Clone)]
pub(crate) struct Room {
    /// The average level in decibels, and the average RMS, once one was
    /// heard. Averages, since noise has peaks well over its own loudness.
    mean: Option<(f32, f32)>,
    /// The mean square deviation from it.
    variance: f32,
    /// The average share of the power at each frequency.
    shares: Vec<f32>,
    /// How much of the power stays where it was, averaged: 0 to 1.
    held: f32,
    /// Seconds since there was a sure beat, up to [`BEAT_KEPT`], and how
    /// loud it was.
    since_beat: Option<(f32, f32)>,
    /// Whether something is playing.
    open: bool,
}

impl Room {
    /// A room nothing was heard in yet, for spectra of `bins` magnitudes.
    pub(crate) fn new(bins: usize) -> Self {
        Self {
            mean: None,
            variance: 0.0,
            shares: vec![0.0; bins],
            held: 0.0,
            since_beat: None,
            open: false,
        }
    }

    /// Forgets all that was heard. No allocation.
    pub(crate) fn forget(&mut self) {
        self.mean = None;
        self.variance = 0.0;
        self.shares.fill(0.0);
        self.held = 0.0;
        self.since_beat = None;
        self.open = false;
    }

    /// Takes one hop's `spectrum` and says how much of its power stays at
    /// the frequencies it has been at: the overlap of the shares now with
    /// their average, over what the two cover together.
    fn hold(&mut self, spectrum: &[f32], step: f32) -> f32 {
        let power: f32 = spectrum.iter().map(|m| m * m).sum();
        if power > 0.0 {
            let (mut both, mut either) = (0.0, 0.0);
            for (average, m) in self.shares.iter_mut().zip(spectrum) {
                let share = m * m / power;
                both += share.min(*average);
                either += share.max(*average);
                *average += (share - *average) * step;
            }
            self.held += (both / either.max(f32::MIN_POSITIVE) - self.held) * step;
        }
        self.held
    }

    /// Takes one hop of `dt` seconds: its spectrum, the level of each band,
    /// and the whole signal's RMS, with the tempo confidence so far. Returns
    /// whether something is playing. No allocation.
    pub(crate) fn hear(
        &mut self,
        spectrum: &[f32],
        bands: impl Iterator<Item = f32>,
        rms: f32,
        dt: f32,
        beat: f32,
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
        let held = self.hold(spectrum, step);
        let stricter = match noise {
            RoomNoise::Ignored => 1.0,
            RoomNoise::IgnoredMore => STRICTER,
            RoomNoise::Heard => 0.0,
        };
        self.since_beat = if beat > SURE_BEAT {
            // The tempo stays sure for seconds after the music: what comes
            // then is not how loud the beat was.
            let was = self.since_beat.map_or(0.0, |(_, was)| was);
            Some((0.0, loudness.max(was * decay(dt, BEAT_KEPT))))
        } else {
            self.since_beat
                .map(|(since, was)| {
                    let pace = if loudness > AS_LOUD * was {
                        BREAK_PACE
                    } else {
                        1.0
                    };
                    (since + dt * pace, was)
                })
                .filter(|(since, _)| *since < BEAT_KEPT)
        };
        let anything = noise == RoomNoise::Heard;
        let loud = match noise {
            RoomNoise::IgnoredMore => LOUDER_RMS,
            RoomNoise::Ignored | RoomNoise::Heard => LOUD_RMS,
        };
        self.open = (moved > stricter * if self.open { CLOSE_DB } else { OPEN_DB }
            && (anything || self.since_beat.is_some()))
            || (held > if self.open { TONE_LOST } else { TONE_HELD } && loudness > TONE_RMS)
            || loudness > loud;
        self.open
    }
}

#[cfg(test)]
mod tests {
    use crate::analyzer::Analyzer;
    use crate::events::EventDetector;
    use crate::fixtures::{self, FPS, RATE};
    use crate::offline;
    use crate::tempo::BPM_DEFAULT;
    use crate::window::Window;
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
    fn a_window_makes_no_music_of_silence_or_of_a_tone_in_the_room() -> Result<()> {
        // A narrow window right on the one thing there is to hear, and moved
        // there half way, when its channel forgets fast (D1330).
        let seconds = 20.0;
        let hum: Vec<f32> = room(10.0_f32.powf(-65.0 / 20.0), seconds)
            .into_iter()
            .zip(fixtures::tone(1_000.0, 0.0015, seconds, RATE))
            .map(|(noise, tone)| noise + tone)
            .collect();
        let silence = vec![0.0; hum.len()];
        for (what, sound) in [("silence", silence), ("a quiet tone", hum)] {
            let mut analyzer = Analyzer::new(RATE);
            let mut events = EventDetector::default();
            let (first, second) = sound.split_at(sound.len() / 2);
            let mut wrong = Vec::new();
            for (samples, window) in [
                (first, Window::new(900.0, 1_100.0)),
                (second, Window::new(990.0, 1_010.0)),
            ] {
                analyzer.set_window(window);
                offline::run(&mut analyzer, samples, FPS, |time, frame| {
                    let beat = ["syn_OnBeat", "syn_BeatTime", "syn_Hits", "syn_Level"]
                        .map(|name| frame.scalar(name).unwrap_or(f32::MAX));
                    let heard = frame.heard();
                    let event = events.hear(1.0 / FPS, heard);
                    if frame.playing
                        || heard.energy != [0.0; 2]
                        || event.is_some()
                        || beat.iter().chain(&frame.window).any(|value| *value > 0.02)
                        || frame.scalar("syn_BPM") != Some(BPM_DEFAULT)
                    {
                        wrong.push((time, beat, frame.window, frame.scalar("syn_BPM")));
                    }
                });
            }
            assert!(
                wrong.is_empty(),
                "{what} is no music, whatever the window: {:?} and {} more",
                wrong.first(),
                wrong.len()
            );
        }
        Ok(())
    }

    /// When kicks of `gain` over a room at -65 dBFS are first a hit, and the
    /// beats counted in ten seconds of them.
    fn kicks_over_a_room(gain: f32, microphone: bool) -> Result<(f32, f32)> {
        let kicks = fixtures::kicks(120.0, 10.0, RATE);
        let quiet: Vec<f32> = room(10.0_f32.powf(-65.0 / 20.0), 10.0)
            .into_iter()
            .zip(kicks)
            .map(|(noise, kick)| noise + gain * kick)
            .collect();
        let mut analyzer = Analyzer::new(RATE);
        analyzer.set_microphone(microphone);
        let mut heard_at = None;
        let mut beats = 0.0;
        offline::run(&mut analyzer, &quiet, FPS, |time, frame| {
            if heard_at.is_none() && frame.scalar("syn_BassHits").unwrap_or_default() > 0.5 {
                heard_at = Some(time);
            }
            beats = frame.scalar("syn_BeatTime").unwrap_or_default();
        });
        Ok((heard_at.context("the kicks were never heard")?, beats))
    }

    #[test]
    fn loud_music_is_heard_soon_and_quiet_music_by_its_beat() -> Result<()> {
        // About -22 dBFS in a microphone, and -50 from the computer itself.
        for (gain, microphone, within) in [(0.7, true, 1.5), (0.03, false, 0.5)] {
            let (at, beats) = kicks_over_a_room(gain, microphone)?;
            assert!(at < within, "a kick is a hit from {at} s");
            assert!(
                (17.0..=21.0).contains(&beats),
                "20 kicks are about 20 beats: {beats}"
            );
        }
        // Quieter, a microphone's kicks move as much as talk does. Only
        // the beat tells them apart, once there is one.
        let (at, beats) = kicks_over_a_room(0.03, true)?;
        assert!(at < 5.0, "heard as soon as the beat is sure: {at}");
        assert!(beats >= 10.0, "and every kick from there: {beats}");
        Ok(())
    }

    /// Noise that swells and dips at no steady pace, a band at a time, as
    /// talk and movement across a room do.
    fn people(rms: f32, seconds: f32) -> Vec<f32> {
        let all = room(rms, seconds);
        // One pole at about 900 Hz.
        let step = 1.0 - (-std::f32::consts::TAU * 900.0 / RATE as f32).exp();
        let mut held = 0.0_f32;
        let low: Vec<f32> = all
            .iter()
            .map(|x| {
                held += (x - held) * step;
                held
            })
            .collect();
        let swell = |t: f32, seed: f32| {
            let slow = (t * 2.3 + seed).sin() + (t * 3.7 + 2.0 * seed).sin() + (t * 5.9).sin();
            10.0_f32.powf(slow * 3.0 / 20.0)
        };
        low.into_iter()
            .zip(all)
            .enumerate()
            .map(|(i, (low, all))| {
                let t = i as f32 / RATE as f32;
                0.6 * low * swell(t, 1.0) + 0.4 * (all - low) * swell(t, 4.0)
            })
            .collect()
    }

    #[test]
    fn people_across_the_room_are_not_music_and_the_computers_own_sound_is() -> Result<()> {
        let run = |microphone: bool, db: f32| {
            let sound = people(10.0_f32.powf(db / 20.0), 20.0);
            let mut analyzer = Analyzer::new(RATE);
            analyzer.set_microphone(microphone);
            let (mut open, mut frames) = (0.0, 0.0);
            offline::run(&mut analyzer, &sound, FPS, |_, frame| {
                open += if frame.playing { 1.0 } else { 0.0 };
                frames += 1.0;
            });
            open / frames
        };
        for db in [-54.0, -44.0, -38.0] {
            let share = run(true, db);
            assert!(share < 0.05, "{db} dBFS: heard as music for {share} of it");
        }
        let computer = run(false, -54.0);
        assert!(computer > 0.95, "missed: heard for {computer} of it");
        Ok(())
    }

    #[test]
    fn a_long_break_stays_music_and_talk_after_the_music_does_not() -> Result<()> {
        // Kicks a microphone hears by their beat, then a minute with none.
        let kicks: Vec<f32> = fixtures::kicks(120.0, 15.0, RATE)
            .iter()
            .map(|x| x * 0.1)
            .collect();
        let was = (kicks.iter().map(|x| x * x).sum::<f32>() / kicks.len() as f32).sqrt();
        for (share, stays) in [(0.6, true), (0.1, false)] {
            let mut sound = kicks.clone();
            sound.extend(people(was * share, 60.0));
            let mut analyzer = Analyzer::new(RATE);
            let mut heard = false;
            offline::run(&mut analyzer, &sound, FPS, |time, frame| {
                heard |= time < 15.0 && frame.playing;
            });
            assert!(heard, "the kicks are music");
            assert_eq!(
                analyzer.frame().playing,
                stays,
                "a minute later, at {share} of the loudness"
            );
        }
        Ok(())
    }

    #[test]
    fn another_device_is_not_heard_by_the_music_of_the_last() -> Result<()> {
        let mut analyzer = Analyzer::new(RATE);
        analyzer.set_microphone(false);
        offline::run(
            &mut analyzer,
            &fixtures::kicks(120.0, 10.0, RATE),
            FPS,
            |_, _| {},
        );
        assert!(analyzer.frame().playing, "the computer plays");
        analyzer.input_opened();
        analyzer.set_microphone(true);
        analyzer.rebase_gain();
        let mut hits = 0.0_f32;
        // What was already fading is over in a moment.
        offline::run(&mut analyzer, &room(0.003, 12.0), FPS, |time, frame| {
            if time > 1.0 {
                hits = hits.max(frame.scalar("syn_Hits").unwrap_or(f32::MAX));
            }
        });
        assert!(
            hits < 0.02,
            "the room behind the new one is no music: {hits}"
        );
        assert!(!analyzer.frame().playing, "and nothing plays");
        Ok(())
    }

    #[test]
    fn a_told_tempo_runs_over_talk_and_the_levels_do_not() -> Result<()> {
        let mut analyzer = Analyzer::new(RATE);
        analyzer.set_bpm(100.0);
        offline::run(&mut analyzer, &people(0.006, 12.0), FPS, |_, _| {});
        let frame = analyzer.frame();
        assert!(!frame.playing, "talk is no music");
        assert_eq!(frame.heard().energy, [0.0; 2], "nor is it a breakdown");
        assert!(frame.scalar("syn_Level") < Some(0.02), "no level");
        assert!(frame.scalar("syn_BPMConfidence") > Some(0.9), "it was told");
        assert!(
            (15.0..=21.0).contains(&frame.grid_beats),
            "12 s at 100 BPM: {}",
            frame.grid_beats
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
        // Quieter, with the noise of any real input around it: under
        // LOUD_RMS, so only its steadiness can tell.
        for amplitude in [0.02, 0.03] {
            for freq in [55.0, 440.0, 5000.0] {
                for floor in [0.0, 1.0e-4, 1.0e-3] {
                    let sound: Vec<f32> = fixtures::tone(freq, amplitude, 6.0, RATE)
                        .into_iter()
                        .zip(room(1.0, 6.0))
                        .map(|(tone, noise)| tone + floor * noise)
                        .collect();
                    let (level, playing) = most(&sound, "syn_Level")?;
                    assert!(
                        playing && level > 0.9,
                        "{freq} Hz at {amplitude} over {floor}: {level}"
                    );
                }
            }
        }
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

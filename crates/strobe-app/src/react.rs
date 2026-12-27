// ============================================================================
// Module:       strobe_app::react
// Description:  What the music says to the controls that react: an audio
//               frame, and the run's counts of drops, breakdowns and songs,
//               as strobe-scene's Signals.
//
// Dependencies: strobe-audio (AudioFrame, events); strobe-scene (react,
//               SCALARS); crate::show::beat
// ============================================================================

//! Feeding reactions (D1220).
//!
//! `strobe_scene::control::react` is a pure model of numbers. This turns the
//! app's sound into them: the bands and the tempo from the frame every scene
//! already gets, bars from the same reading the playlist counts them by
//! ([`BeatReader`]), so a reaction's downbeat, the beat dots and a cue that
//! ends on a bar never disagree, and [`Moments`] for what happens once.
//!
//! Moments are counts, not flags. Up to four scenes step in one frame (the
//! playing one, the one fading out, one warming up, one staged) and each
//! notices a count that grew, whichever steps first.

use crate::show::beat::BeatReader;
use strobe_audio::AudioFrame;
use strobe_audio::events::{Event, EventDetector};
use strobe_audio::frame::Heard;
use strobe_audio::response::Sensitivity;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::Signals;

/// What the run has heard happen so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Moments {
    /// Drops heard.
    pub drops: u64,
    /// Breakdowns heard.
    pub breakdowns: u64,
    /// New songs, heard or said by the operator.
    pub songs: u64,
}

/// Listens for the run's moments: a playlist has an ear of its own, but a
/// scene playing without one drops too.
#[derive(Debug, Default)]
pub struct Ear {
    detector: EventDetector,
    moments: Moments,
}

impl Ear {
    /// Chooses how readily a drop and a breakdown are called (D1230).
    pub fn set_sensitivity(&mut self, sensitivity: Sensitivity) {
        self.detector.set_sensitivity(sensitivity);
    }

    /// Hears `dt` seconds of sound. A handful of multiplies, no allocation.
    pub fn hear(&mut self, dt: f32, heard: Heard) {
        match self.detector.hear(dt, heard) {
            Some(Event::Drop) => self.moments.drops += 1,
            Some(Event::Breakdown) => self.moments.breakdowns += 1,
            None => {}
        }
    }

    /// Another song started.
    pub fn new_song(&mut self) {
        self.moments.songs += 1;
    }

    /// The counts so far.
    pub fn moments(&self) -> Moments {
        self.moments
    }
}

/// The scalars of the five bands, in `react::Band`'s order.
const LEVELS: [&str; 5] = [
    "syn_Level",
    "syn_BassLevel",
    "syn_MidLevel",
    "syn_MidHighLevel",
    "syn_HighLevel",
];

/// The same bands' hits.
const HITS: [&str; 5] = [
    "syn_Hits",
    "syn_BassHits",
    "syn_MidHits",
    "syn_MidHighHits",
    "syn_HighHits",
];

/// Reads a frame's [`Signals`]. Where each scalar sits is looked up once.
#[derive(Debug, Clone, Copy)]
pub struct SignalReader {
    beat: BeatReader,
    levels: [Option<usize>; 5],
    hits: [Option<usize>; 5],
}

impl SignalReader {
    /// Finds the scalars.
    pub fn new() -> Self {
        let find = |name: &str| SCALARS.iter().position(|candidate| *candidate == name);
        Self {
            beat: BeatReader::new(),
            levels: LEVELS.map(find),
            hits: HITS.map(find),
        }
    }

    /// What `frame` and `moments` say this frame. The window is the frame's
    /// own number, since no uniform holds it (D1330).
    pub fn read(&self, frame: &AudioFrame, moments: Moments) -> Signals {
        let at = |index: Option<usize>| {
            index
                .and_then(|i| frame.scalars.get(i))
                .copied()
                .unwrap_or(0.0)
        };
        let beat = self
            .beat
            .read(&frame.scalars, frame.grid_beats, frame.downbeat);
        let [level, hit] = frame.window;
        let with = |[all, bass, mid, mid_high, high]: [f32; 5], window: f32| {
            [all, bass, mid, mid_high, high, window]
        };
        Signals {
            levels: with(self.levels.map(at), level),
            hits: with(self.hits.map(at), hit),
            bpm: beat.bpm,
            beats: beat.beats,
            downbeat: beat.downbeat,
            drops: moments.drops,
            breakdowns: moments.breakdowns,
            songs: moments.songs,
        }
    }
}

impl Default for SignalReader {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use strobe_scene::control::react::{Band, Follow, Source};
    use strobe_scene::control::{ControlBank, Reaction};
    use strobe_scene::scene::SceneDef;

    #[test]
    fn every_band_has_its_scalars() {
        let reader = SignalReader::new();
        assert!(
            reader
                .levels
                .iter()
                .chain(&reader.hits)
                .all(Option::is_some),
            "a renamed scalar would leave a band silent"
        );
        assert_eq!(
            Band::ALL.map(Band::index),
            [0, 1, 2, 3, 4, 5],
            "and they are in the bands' order, the window after them"
        );
    }

    #[test]
    fn the_synthetic_track_moves_a_control_and_its_grid_is_read() -> Result<()> {
        let mut audio = crate::audio::AudioInput::new(false);
        let reader = SignalReader::new();
        let json = r#"{ "CONTROLS": [ { "NAME": "zoom", "TYPE": "slider" } ] }"#;
        let mut bank = ControlBank::new(SceneDef::parse(json, "t")?.controls)?;
        let source = Source::Band {
            band: Band::Bass,
            follow: Follow::Hits,
        };
        let def = bank.shared_defs();
        if let Some(def) = def.first() {
            bank.set_reaction(0, Reaction::new(source, def, &[0.0; 3]));
        }
        let mut high = 0.0_f32;
        let mut beats = 0.0;
        for _ in 0..120 {
            audio.advance(1.0 / 60.0);
            let moments = audio.moments();
            let signals = reader.read(audio.frame_at(0.0), moments);
            beats = signals.beats;
            bank.tick_with(1.0 / 60.0, 1.0, &signals);
            high = high.max(bank.output(0).map_or(0.0, |v| v[0]));
        }
        assert!(high > 0.3, "a kick shows: {high}");
        assert!((beats - 4.0).abs() < 0.05, "two seconds at 120: {beats}");
        Ok(())
    }

    #[test]
    fn the_windows_numbers_reach_the_reaction_that_asks_for_them() {
        let mut frame = AudioFrame::silent(strobe_audio::Layout::default());
        frame.window = [0.25, 0.75];
        let signals = SignalReader::new().read(&frame, Moments::default());
        let window = Band::Window.index();
        assert_eq!(
            (signals.levels[window], signals.hits[window]),
            (0.25, 0.75),
            "level and hits, the right way round"
        );
    }

    #[test]
    fn a_frame_of_forty_reactions_allocates_nothing() -> Result<()> {
        // D1219: nothing on the heap per frame, whatever reacts to what.
        let controls: Vec<String> = (0..40)
            .map(|n| format!(r#"{{ "NAME": "c{n}", "TYPE": "slider smooth", "PARAMS": 0.1 }}"#))
            .collect();
        let json = format!(r#"{{ "CONTROLS": [ {} ] }}"#, controls.join(","));
        let mut bank = ControlBank::new(SceneDef::parse(&json, "t")?.controls)?;
        let sources = [
            Source::Band {
                band: Band::Bass,
                follow: Follow::Level,
            },
            Source::Event {
                event: strobe_scene::control::react::Event::Downbeat,
            },
            Source::Lfo {
                shape: strobe_scene::control::react::Shape::Drift,
                rate: strobe_scene::control::react::Rate::Beats(4.0),
                both: true,
            },
        ];
        let defs = bank.shared_defs();
        for ((index, def), source) in defs.iter().enumerate().zip(sources.iter().cycle()) {
            let mut reaction = Reaction::new(*source, def, &[0.5; 3]);
            // Every other downbeat steps along instead (D1358).
            reaction.step = (index % 2 == 0).then_some(strobe_scene::control::react::Steps {
                shape: strobe_scene::control::react::Shape::Exponential,
                count: 6,
            });
            bank.set_reaction(index, reaction);
        }
        assert_eq!(bank.reactions().count(), 40, "all of them react");
        let mut audio = crate::audio::AudioInput::new(false);
        let reader = SignalReader::new();
        for _ in 0..180 {
            audio.advance(1.0 / 60.0);
            let moments = audio.moments();
            let frame = audio.frame_at(0.0);
            let counted = allocation_counter::measure(|| {
                bank.tick_with(1.0 / 60.0, 1.0, &reader.read(frame, moments));
            });
            assert_eq!(counted.count_total, 0, "a frame allocated");
        }
        Ok(())
    }

    #[test]
    fn the_ear_counts_a_breakdown_and_its_drop() {
        let mut ear = Ear::default();
        let mut hear = |seconds: f32, energy: [f32; 2]| {
            for _ in 0..(seconds * 60.0) as u32 {
                ear.hear(
                    1.0 / 60.0,
                    Heard {
                        energy,
                        ..Heard::default()
                    },
                );
            }
            ear.moments()
        };
        hear(30.0, [0.3, 0.2]);
        let quiet = hear(6.0, [0.1, 0.005]);
        assert_eq!((quiet.breakdowns, quiet.drops), (1, 0), "the bass went");
        let loud = hear(4.0, [0.3, 0.2]);
        assert_eq!((loud.breakdowns, loud.drops), (1, 1), "and came back");
    }
}

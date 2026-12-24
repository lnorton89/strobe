// ============================================================================
// Module:       strobe_audio::events
// Description:  Song-structure events from the analyser's levels: a
//               breakdown (the bass falls away and stays away) and a drop
//               (the energy comes back after one), for playlist advance.
//
// Dependencies: crate::{frame, pulse, response, smoothing}
// ============================================================================

//! Breakdowns and drops (backlog P-01, D226).
//!
//! A playlist cue can end on `audio-drop` or `audio-breakdown`; the clock
//! already acts on those events, and this is where they come from. The
//! detector reads the frame's raw energies (`AudioFrame::energy`: the RMS
//! of the whole signal and of the bass, before the analyser normalises them
//! to a recent peak, which over a long breakdown would lift the quiet back
//! up) and keeps a short and a long average of each. Everything is a ratio
//! between those averages, so the input gain does not matter:
//!
//! - **Breakdown:** the short bass average stays under
//!   [`BREAKDOWN_RATIO`] of the long one for [`BREAKDOWN_HOLD`] seconds,
//!   while there is still sound. Reported once, when the hold is met.
//! - **Drop:** after a breakdown, the short level and bass averages climb
//!   back to [`DROP_RATIO`] of what they were before it.
//!
//! A breakdown is not waited in for ever (D1155). The next track may be
//! quieter than the one that broke down, or the operator may turn the input
//! down, and then the old energy never returns: after [`SETTLED_HOLD`]
//! seconds of bass that no longer counts as fallen away, or
//! [`BREAKDOWN_MAX`] in all, what is heard is the new normal and the next
//! breakdown can be called. Neither is reported as a drop.
//!
//! What keeps it from lying:
//!
//! - **One transient is not a structure.** Every condition has to hold for a
//!   while, not a frame, and two events of the same kind are at least
//!   [`MIN_GAP`] apart. A drop may follow its own breakdown sooner: that is
//!   the shape being looked for.
//! - **Silence is not a breakdown.** A level under [`ABSENT`] (a device
//!   unplugged, a paused player) is no audio: nothing is reported, the
//!   averages start over when sound returns, and the first [`MIN_GAP`] after
//!   that reports nothing. Only music that stops for a few beats and returns
//!   on the bar carries on, with a drop (D1232); an input that was opened
//!   again in between does not, so a reconnect cannot pass for one.
//! - **Frame-rate independent.** Every average steps by `dt`; a stall
//!   longer than [`MAX_STEP`] is skipped rather than smeared.
//!
//! The thresholds are first estimates against synthetic structure; real
//! sets will tune them (the decision log says how to reopen).

use crate::frame::Heard;
use crate::pulse::{Pulse, Stop};
use crate::response::Sensitivity;
use crate::smoothing::blend;

/// A song-structure event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The bass fell away and stayed away.
    Breakdown,
    /// The energy came back after a breakdown.
    Drop,
}

/// The short averages' time constant, in seconds.
const SHORT_TAU: f32 = 0.4;

/// The long averages' time constant, in seconds.
const LONG_TAU: f32 = 20.0;

/// A breakdown is the short bass average under this share of the long one.
pub const BREAKDOWN_RATIO: f32 = 0.4;

/// For this long, in seconds.
pub const BREAKDOWN_HOLD: f32 = 2.0;

/// A drop is the energy back to this share of what it was before the
/// breakdown.
pub const DROP_RATIO: f32 = 0.8;

/// Bass back over [`BREAKDOWN_RATIO`] for this long, in seconds, without the
/// drop having come is another track or another gain, not a breakdown: ten
/// bars, longer than a build-up holds a half-loud bass line.
const SETTLED_HOLD: f32 = 20.0;

/// The longest a drop is waited for, in seconds: over any break (64 bars at
/// 128 BPM are 120).
const BREAKDOWN_MAX: f32 = 180.0;

/// Below this RMS (-80 dBFS) there is no audio, not a quiet passage.
pub const ABSENT: f32 = 1e-4;

/// The long bass average must be at least this share of the long whole
/// before a breakdown can be called: a track that never had bass has
/// nothing to break down from.
const ACTIVE_SHARE: f32 = 0.1;

/// Two events of the same kind are at least this far apart, in seconds.
pub const MIN_GAP: f32 = 8.0;

/// Below this share of what the music was there is no audio either
/// (-30 dB): a microphone hears the room between two songs, and that is a
/// gap, not a breakdown with a drop at the end of it (D1231).
pub const ROOM_SHARE: f32 = 0.03;

/// The level under which there is no audio, for music that was `loud`, after
/// `silent` seconds of it. Sound is back at twice what it went at, or a room
/// near the line would cut one pause into many.
pub(crate) fn absent_under(loud: f32, silent: f32) -> f32 {
    let back = if silent > 0.0 { 2.0 } else { 1.0 };
    ABSENT.max(back * ROOM_SHARE * loud)
}

/// Time constant with which the loudness of music that stopped is
/// forgotten, in seconds, so a much quieter input is heard in the end.
const FORGET_TAU: f32 = 15.0;

/// For this long after a stop, in seconds, the short averages are quick, so
/// that the drop is called on its first beat and not half a second later.
const RUSH: f32 = 0.5;

/// The short averages' time constant then, in seconds.
const RUSH_TAU: f32 = 0.05;

/// A silence shorter than this, in seconds, is a rest in the music: a sparse
/// breakdown is full of them.
const ABSENT_HOLD: f32 = 0.8;

/// Seconds of silence before the loudness of the music begins to be
/// forgotten.
const FORGET_AFTER: f32 = 5.0;

/// A frame step longer than this (a stall, a suspended laptop) is skipped.
pub const MAX_STEP: f32 = 0.5;

/// Where the detector is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    /// No audio: nothing is measured.
    Absent,
    /// Listening; `low` is how long the bass has been under the line.
    Normal { low: f32 },
    /// In a breakdown, waiting for the energy to return to what it was
    /// (`level` and `bass`, the long averages when it began), for `waited`
    /// seconds so far, the last `settled` of them with the bass back over the
    /// breakdown's line.
    Breakdown {
        level: f32,
        bass: f32,
        waited: f32,
        settled: f32,
    },
}

/// Turns a stream of levels into breakdowns and drops (see the module
/// docs). Cheap: a handful of multiplies a frame, no allocation.
#[derive(Debug, Clone)]
pub struct EventDetector {
    state: State,
    level_short: f32,
    bass_short: f32,
    level_long: f32,
    bass_long: f32,
    /// Seconds until another breakdown, and another drop, may be reported.
    quiet: [f32; 2],
    /// Seconds the level has been under [`ABSENT`].
    silent: f32,
    /// How loud the music was, for telling the room from it.
    loud: f32,
    /// The beat when the sound went (D1232).
    stop: Stop,
    /// Seconds left of the quick averages after a stop.
    rush: f32,
    /// How many times the input had been opened.
    inputs: u32,
    /// How readily an event is called.
    sensitivity: Sensitivity,
}

impl Default for EventDetector {
    fn default() -> Self {
        Self {
            state: State::Absent,
            level_short: 0.0,
            bass_short: 0.0,
            level_long: 0.0,
            bass_long: 0.0,
            quiet: [MIN_GAP; 2],
            silent: 0.0,
            loud: 0.0,
            stop: Stop::default(),
            rush: 0.0,
            inputs: 0,
            sensitivity: Sensitivity::default(),
        }
    }
}

/// `event`'s slot in [`EventDetector::quiet`].
const fn slot(event: Event) -> usize {
    match event {
        Event::Breakdown => 0,
        Event::Drop => 1,
    }
}

impl EventDetector {
    /// Chooses how readily a breakdown and a drop are called (D1230).
    pub fn set_sensitivity(&mut self, sensitivity: Sensitivity) {
        self.sensitivity = sensitivity;
    }

    /// Listens to one frame, `dt` seconds after the last, and returns the
    /// event it completes, if any.
    pub fn hear(&mut self, dt: f32, heard: Heard) -> Option<Event> {
        if self.inputs != heard.inputs {
            self.inputs = heard.inputs;
            // The gap was the device's: nothing carries on across it.
            self.state = State::Absent;
        }
        let [level, bass] = heard.energy;
        self.step(dt, level, bass, heard.pulse)
    }

    /// Takes one frame's raw energies (`AudioFrame::energy`: the whole
    /// signal's RMS and the bass band's), `dt` seconds after the last.
    /// Returns the event this frame completes, if any. `pulse` is where the
    /// beat is, when that is known: with it, music that stops for a few
    /// beats and returns on the bar is a drop.
    pub fn step(&mut self, dt: f32, level: f32, bass: f32, pulse: Option<Pulse>) -> Option<Event> {
        if !dt.is_finite() || dt <= 0.0 || dt > MAX_STEP {
            return None;
        }
        let level = if level.is_finite() {
            level.max(0.0)
        } else {
            0.0
        };
        let bass = if bass.is_finite() { bass.max(0.0) } else { 0.0 };
        for quiet in &mut self.quiet {
            *quiet = (*quiet - dt).max(0.0);
        }

        self.stop.hear(dt, pulse);
        if level < absent_under(self.loud, self.silent) {
            self.silent += dt;
            if self.silent > FORGET_AFTER {
                self.loud *= 1.0 - blend(dt, FORGET_TAU);
            }
            return None;
        }
        // Sound. After a rest nothing has changed; after a longer silence
        // it is the music that stopped, or something new.
        let silent = std::mem::take(&mut self.silent);
        if self.state != State::Absent && silent >= ABSENT_HOLD {
            self.level_short = level;
            self.bass_short = bass;
            let before = match self.state {
                State::Breakdown { level, bass, .. } => [level, bass],
                State::Normal { .. } | State::Absent => [self.level_long, self.bass_long],
            };
            self.state = if self.stop.carries_on(silent) {
                self.rush = RUSH;
                State::Breakdown {
                    level: before[0],
                    bass: before[1],
                    waited: 0.0,
                    settled: 0.0,
                }
            } else {
                State::Absent
            };
        }
        if self.state == State::Absent {
            // Start the averages here, and wait before trusting them.
            self.level_short = level;
            self.bass_short = bass;
            self.level_long = level;
            self.bass_long = bass;
            self.quiet = [MIN_GAP; 2];
            self.state = State::Normal { low: 0.0 };
            return None;
        }

        let short = blend(dt, if self.rush > 0.0 { RUSH_TAU } else { SHORT_TAU });
        self.rush = (self.rush - dt).max(0.0);
        self.level_short += (level - self.level_short) * short;
        self.bass_short += (bass - self.bass_short) * short;
        self.loud = self.loud.max(self.level_long);
        let frozen = matches!(self.state, State::Breakdown { .. });
        if !frozen {
            // A breakdown must not become the new normal it is compared to.
            let long = blend(dt, LONG_TAU);
            self.level_long += (level - self.level_long) * long;
            self.bass_long += (bass - self.bass_long) * long;
        }

        let ratio = self.sensitivity.pick(0.28, BREAKDOWN_RATIO, 0.55);
        let hold = self.sensitivity.pick(4.0, BREAKDOWN_HOLD, 1.5);
        let returned = self.sensitivity.pick(0.9, DROP_RATIO, 0.65);
        match self.state {
            State::Absent => None,
            State::Normal { low } => {
                let under = self.bass_long >= ACTIVE_SHARE * self.level_long
                    && self.bass_short < ratio * self.bass_long;
                let low = if under { low + dt } else { 0.0 };
                if low >= hold {
                    self.state = State::Breakdown {
                        level: self.level_long,
                        bass: self.bass_long,
                        waited: 0.0,
                        settled: 0.0,
                    };
                    return self.report(Event::Breakdown);
                }
                self.state = State::Normal { low };
                None
            }
            State::Breakdown {
                level,
                bass,
                waited,
                settled,
            } => {
                let back =
                    self.level_short >= returned * level && self.bass_short >= returned * bass;
                if !back {
                    let waited = waited + dt;
                    let settled = if self.bass_short >= ratio * bass {
                        settled + dt
                    } else {
                        0.0
                    };
                    self.state = if settled >= SETTLED_HOLD || waited >= BREAKDOWN_MAX {
                        self.level_long = self.level_short;
                        self.bass_long = self.bass_short;
                        State::Normal { low: 0.0 }
                    } else {
                        State::Breakdown {
                            level,
                            bass,
                            waited,
                            settled,
                        }
                    };
                    return None;
                }
                self.state = State::Normal { low: 0.0 };
                self.report(Event::Drop)
            }
        }
    }

    /// `event`, unless one of its kind was reported less than [`MIN_GAP`]
    /// ago.
    fn report(&mut self, event: Event) -> Option<Event> {
        let quiet = self.quiet.get_mut(slot(event))?;
        if *quiet > 0.0 {
            return None;
        }
        *quiet = MIN_GAP;
        Some(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One section of a synthetic track: seconds, level, bass.
    type Part = (f32, f32, f32);

    /// Every event `parts` produce at `fps`, with the time it came.
    fn run(parts: &[Part], fps: f32) -> Vec<(f32, Event)> {
        let mut detector = EventDetector::default();
        let dt = 1.0 / fps;
        let mut time = 0.0_f32;
        let mut events = Vec::new();
        for (seconds, level, bass) in parts {
            let frames = (seconds * fps).round() as usize;
            for frame in 0..frames {
                // A little movement, as real levels have; silence has none.
                let wobble = if frame % 2 == 0 { 1.05 } else { 0.95 };
                if let Some(event) = detector.step(dt, level * wobble, bass * wobble, None) {
                    events.push((time, event));
                }
                time += dt;
            }
        }
        events
    }

    const MUSIC: Part = (30.0, 0.7, 0.8);

    #[test]
    fn steady_music_has_no_structure() {
        assert!(
            run(&[MUSIC, MUSIC], 60.0).is_empty(),
            "a minute of the same"
        );
    }

    #[test]
    fn a_breakdown_then_a_drop_are_reported_once_each() {
        let events = run(&[MUSIC, (8.0, 0.25, 0.05), (10.0, 0.7, 0.8)], 60.0);
        let kinds: Vec<Event> = events.iter().map(|(_, e)| *e).collect();
        assert_eq!(kinds, [Event::Breakdown, Event::Drop], "{events:?}");
        let (at, _) = events[0];
        assert!(
            (32.0..33.5).contains(&at),
            "the breakdown is called after its hold: {at}"
        );
        let (at, _) = events[1];
        assert!((38.0..39.5).contains(&at), "the drop when it lands: {at}");
    }

    #[test]
    fn a_quieter_track_after_a_breakdown_still_has_its_own_events() {
        // The first track ends in a break; the next plays at `gain` of its
        // level, and has a breakdown and a drop of its own.
        for (gain, wait) in [(0.6, 60.0), (0.3, 240.0)] {
            let quiet = |(seconds, level, bass): Part| (seconds, level * gain, bass * gain);
            let events = run(
                &[
                    MUSIC,
                    (8.0, 0.25, 0.05),
                    quiet((wait, 0.7, 0.8)),
                    quiet((8.0, 0.25, 0.05)),
                    quiet((10.0, 0.7, 0.8)),
                ],
                60.0,
            );
            let kinds: Vec<Event> = events.iter().map(|(_, e)| *e).collect();
            assert_eq!(
                kinds,
                [Event::Breakdown, Event::Breakdown, Event::Drop],
                "at {gain} of the level: {events:?}"
            );
        }
    }

    #[test]
    fn a_long_break_with_a_half_loud_build_still_drops() {
        let events = run(
            &[
                MUSIC,
                (100.0, 0.25, 0.05),
                (15.0, 0.5, 0.45),
                (10.0, 0.7, 0.8),
            ],
            60.0,
        );
        let kinds: Vec<Event> = events.iter().map(|(_, e)| *e).collect();
        assert_eq!(kinds, [Event::Breakdown, Event::Drop], "{events:?}");
    }

    #[test]
    fn a_short_dip_is_not_a_breakdown() {
        let events = run(&[MUSIC, (1.0, 0.25, 0.05), MUSIC], 60.0);
        assert!(events.is_empty(), "one bar of quiet: {events:?}");
    }

    #[test]
    fn silence_and_a_reconnect_report_nothing() {
        // Music, the device goes away, music again at full energy.
        let events = run(&[MUSIC, (6.0, 0.0, 0.0), MUSIC], 60.0);
        assert!(events.is_empty(), "no breakdown, no drop: {events:?}");
        assert!(run(&[(60.0, 0.0, 0.0)], 60.0).is_empty(), "nothing at all");
    }

    #[test]
    fn the_rate_does_not_change_the_answer() {
        let parts = [MUSIC, (8.0, 0.25, 0.05), (10.0, 0.7, 0.8)];
        let slow: Vec<Event> = run(&parts, 30.0).into_iter().map(|(_, e)| e).collect();
        let fast: Vec<Event> = run(&parts, 144.0).into_iter().map(|(_, e)| e).collect();
        assert_eq!(slow, fast, "30 and 144 fps agree");
    }

    #[test]
    fn events_of_one_kind_are_kept_apart() {
        // Two breakdown-drop pairs in quick succession: the second pair
        // comes too soon after the first to be reported.
        let events = run(
            &[
                MUSIC,
                (5.0, 0.25, 0.05),
                (1.0, 0.7, 0.8),
                (5.0, 0.25, 0.05),
                (10.0, 0.7, 0.8),
            ],
            60.0,
        );
        for kind in [Event::Breakdown, Event::Drop] {
            let times: Vec<f32> = events
                .iter()
                .filter(|(_, e)| *e == kind)
                .map(|(t, _)| *t)
                .collect();
            for pair in times.windows(2) {
                assert!(
                    pair[1] - pair[0] >= MIN_GAP - 0.1,
                    "{kind:?}s at least the gap apart: {events:?}"
                );
            }
        }
        assert!(
            events.iter().any(|(_, e)| *e == Event::Drop),
            "the first drop is reported: {events:?}"
        );
    }

    #[test]
    fn the_analyser_s_energies_show_a_breakdown_and_a_drop() {
        use crate::fixtures::{FPS, RATE, kicks, noise};
        let mix = |a: Vec<f32>, b: Vec<f32>| -> Vec<f32> {
            a.iter().zip(&b).map(|(x, y)| x + y).collect()
        };
        // 30 s of kicks over a hiss, 12 s of the hiss alone (a long
        // breakdown, longer than the analyser's peak memory), then the
        // kicks again.
        let mut signal = mix(kicks(128.0, 30.0, RATE), noise(0.05, 30.0, RATE));
        signal.extend(noise(0.05, 12.0, RATE));
        signal.extend(mix(kicks(128.0, 15.0, RATE), noise(0.05, 15.0, RATE)));
        let mut analyzer = crate::Analyzer::new(RATE);
        let mut detector = EventDetector::default();
        let mut events = Vec::new();
        crate::offline::run(&mut analyzer, &signal, FPS, |time, frame| {
            let [whole, bass] = frame.energy;
            if let Some(event) = detector.step(1.0 / FPS, whole, bass, frame.pulse) {
                events.push((time, event));
            }
        });
        let kinds: Vec<Event> = events.iter().map(|(_, e)| *e).collect();
        assert_eq!(kinds, [Event::Breakdown, Event::Drop], "{events:?}");
        assert!(
            events
                .first()
                .is_some_and(|(t, _)| (30.0..34.0).contains(t)),
            "the breakdown early in the hiss: {events:?}"
        );
        assert!(
            events.get(1).is_some_and(|(t, _)| (42.0..44.0).contains(t)),
            "the drop when the kicks return: {events:?}"
        );
    }

    #[test]
    fn the_room_between_two_songs_is_no_breakdown_and_the_next_song_no_drop() {
        let mut detector = EventDetector::default();
        for (seconds, level, bass) in [(40.0, 0.2, 0.15), (5.0, 0.0018, 0.001), (20.0, 0.2, 0.15)] {
            for _ in 0..(seconds * 60.0) as usize {
                let event = detector.step(1.0 / 60.0, level, bass, None);
                assert_eq!(event, None, "at level {level}");
            }
        }
    }

    #[test]
    fn a_shallower_breakdown_is_called_only_when_asked_for() {
        for (sensitivity, expected) in [
            (Sensitivity::Low, 0),
            (Sensitivity::Normal, 0),
            (Sensitivity::High, 2),
        ] {
            let mut detector = EventDetector::default();
            detector.set_sensitivity(sensitivity);
            let mut events = 0;
            // The bass falls to half, for eight seconds, and comes back.
            for (seconds, bass) in [(40.0, 0.15), (8.0, 0.075), (12.0, 0.15)] {
                for _ in 0..(seconds * 60.0) as usize {
                    events += usize::from(detector.step(1.0 / 60.0, 0.2, bass, None).is_some());
                }
            }
            assert_eq!(
                events, expected,
                "{sensitivity:?}: a breakdown and its drop"
            );
        }
    }

    /// Forty seconds at 120 BPM, `silent` seconds of nothing, then the same
    /// music again: every event, with the seconds since the return.
    fn after_a_stop(silent: f32, reopened: bool) -> Vec<(f32, Event)> {
        let mut detector = EventDetector::default();
        let mut events = Vec::new();
        let dt = 1.0 / 240.0;
        let back = 40.0 + silent;
        for step in 0..((back + 10.0) / dt) as usize {
            let time = step as f32 * dt;
            let (level, bass) = if (40.0..back).contains(&time) {
                (0.0, 0.0)
            } else {
                (0.2, 0.15)
            };
            let pulse = Pulse::new(120.0, 1.0, f64::from(time) * 2.0, [0.0, 1.0]);
            let heard = Heard {
                energy: [level, bass],
                pulse,
                inputs: u32::from(reopened && time > back - 0.1),
            };
            if let Some(event) = detector.hear(dt, heard) {
                events.push((time - back, event));
            }
        }
        events
    }

    #[test]
    fn a_stop_of_a_bar_ends_in_a_drop_on_its_first_beat() {
        let events = after_a_stop(2.0, false);
        let [(after, Event::Drop)] = events.as_slice() else {
            assert_eq!(events, [(0.0, Event::Drop)], "one drop");
            return;
        };
        assert!(
            (0.0..0.1).contains(after),
            "called {after} s after the return"
        );
        // The next song starts anywhere: 2.3 s is 4.6 beats.
        assert_eq!(after_a_stop(2.3, false), [], "a pause between songs");
    }

    #[test]
    fn a_device_that_drops_out_for_a_bar_makes_no_drop() {
        assert_eq!(after_a_stop(2.0, true), [], "the gap was the device's");
        assert!(!after_a_stop(2.0, false).is_empty(), "and this the music's");
    }
}

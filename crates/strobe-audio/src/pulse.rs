// ============================================================================
// Module:       strobe_audio::pulse
// Description:  Where the beat is when the sound stops, and whether it is
//               still there when the sound comes back.
//
// Dependencies: None (module-local).
// ============================================================================

//! Telling a stop in the music from the end of a song (D1232).
//!
//! A producer often cuts everything for a beat or a bar just before the
//! drop. To a level meter that is the same as the pause between two songs:
//! sound, a second or two of nothing, sound. What differs is the beat. After
//! a stop the music returns on the beat it left, usually at the start of a
//! bar; the next song starts wherever its player happens to start it.
//!
//! [`Stop`] therefore counts on from the last tempo and place in the bar the
//! analyser was sure of, not from the grid itself, which may let go of the
//! beat in the silence.

/// The tempo confidence from which a beat is worth counting on.
const SURE: f32 = 0.6;

/// The downbeat confidence from which the bar line is.
const SURE_OF_BAR: f32 = 0.5;

/// How far from a beat, in beats, a return may be: 47 ms at 128 BPM. The
/// grid itself is off by up to about 20 ms.
const NEAR: f64 = 0.1;

/// Seconds a sure beat is counted on from: at 0.1 BPM off, half a minute is
/// 0.05 beats.
const KEPT: f32 = 30.0;

/// The longest stop, in beats: two bars.
const LONGEST: f64 = 8.5;

/// The shortest stop, in beats: one, less what rings into it.
const SHORTEST: f64 = 0.75;

/// Where the beat is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pulse {
    bpm: f32,
    beats: f64,
    bar: Option<f32>,
}

impl Pulse {
    /// The pulse a frame tells: its tempo and that one's confidence, its
    /// grid position, and its downbeat (`AudioFrame::downbeat`). `None` when
    /// the tempo is a guess.
    pub fn new(bpm: f32, confidence: f32, beats: f64, downbeat: [f32; 2]) -> Option<Self> {
        let [offset, sure] = downbeat;
        (bpm.is_finite() && bpm > 0.0 && confidence >= SURE && beats.is_finite()).then_some(Self {
            bpm,
            beats,
            bar: (sure >= SURE_OF_BAR).then_some(offset),
        })
    }
}

/// The last beat that was sure, and a silence counted from it.
///
/// A breakdown has little to hear a tempo in, so the confidence is often gone
/// by the time the stop comes, while the music has kept its beat: the last
/// sure pulse is run on instead, for up to [`KEPT`].
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Stop {
    /// The last sure pulse, and the seconds since.
    last: Option<(Pulse, f32)>,
}

impl Stop {
    /// Takes one frame of `dt` seconds, sounding or silent.
    pub(crate) fn hear(&mut self, dt: f32, pulse: Option<Pulse>) {
        self.last = match (pulse, self.last) {
            (Some(pulse), _) => Some((pulse, 0.0)),
            (None, Some((pulse, age))) if age < KEPT => Some((pulse, age + dt)),
            (None, _) => None,
        };
    }

    /// Whether sound that returns now, after `silent` seconds, is the same music
    /// carrying on.
    pub(crate) fn carries_on(&self, silent: f32) -> bool {
        let Some((at, age)) = self.last else {
            return false;
        };
        let beats = |seconds: f32| f64::from(seconds) * f64::from(at.bpm) / 60.0;
        let passed = beats(silent);
        let now = at.beats + beats(age);
        let beat = now.round();
        let on_the_bar = at
            .bar
            .is_none_or(|bar| (beat - f64::from(bar).round()).rem_euclid(4.0) < 0.5);
        (SHORTEST..=LONGEST).contains(&passed) && (now - beat).abs() <= NEAR && on_the_bar
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(beats: f64, downbeat: [f32; 2]) -> bool {
        // The sound went a little after beat 100 of a 120 BPM song.
        let mut stop = Stop::default();
        stop.hear(0.0, Pulse::new(120.0, 0.9, 100.2, downbeat));
        let silent = ((beats - 0.2) / 2.0) as f32;
        stop.hear(silent, None);
        stop.carries_on(silent)
    }

    #[test]
    fn music_that_returns_on_its_beat_carries_on() {
        let unknown = [0.0, 0.0];
        assert!(after(2.0, unknown), "two beats");
        assert!(after(4.0, unknown), "a bar");
        assert!(after(8.05, unknown), "two bars, 25 ms late");
        assert!(!after(4.5, unknown), "half a beat off");
        assert!(after(1.0, unknown), "one beat");
        assert!(!after(0.5, unknown), "a rest");
        assert!(!after(12.0, unknown), "three bars is a pause");
    }

    #[test]
    fn a_known_bar_line_must_be_where_it_returns() {
        assert!(after(4.0, [0.0, 0.9]), "beat 104 starts a bar");
        assert!(!after(3.0, [0.0, 0.9]), "beat 103 does not");
        assert!(after(3.0, [3.0, 0.9]), "unless bars start on three");
    }

    #[test]
    fn a_guessed_tempo_says_nothing() {
        assert_eq!(Pulse::new(120.0, 0.3, 8.0, [0.0; 2]), None);
        let mut stop = Stop::default();
        stop.hear(2.0, None);
        assert!(!stop.carries_on(2.0), "never sure");
        stop.hear(0.0, Pulse::new(120.0, 0.9, 100.0, [0.0; 2]));
        for _ in 0..16 {
            stop.hear(2.0, None);
        }
        assert!(!stop.carries_on(2.0), "sure half a minute ago");
    }
}

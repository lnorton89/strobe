// ============================================================================
// Module:       strobe_audio::window
// Description:  The frequency window: a band of the operator's own, its edges
//               in Hz, the FFT bins it covers, and the quick picks.
//
// Dependencies: std only
// ============================================================================

//! One band whose edges a person sets (D1330).
//!
//! The four bands of [`crate::bands`] are fixed, because scenes were made
//! against them. A [`Window`] stands beside them: the analyser reads its
//! level and its hits from the spectrum it already has, the same way, and
//! hands them on in [`crate::AudioFrame::window`]. No uniform changes with it.
//!
//! What is asked for and what is heard differ a little, since a spectrum
//! comes in bins (about 23 Hz at 48 kHz). [`Window::heard`] gives the edges of
//! the bins really read, which is what a screen should say.
//!
//! Frequencies are laid out by octaves: [`Window::place`] is where one sits
//! between the lowest and the highest, `0..=1`, for a drawing, a fader or OSC.

use crate::analyzer::FFT_LEN;
use std::ops::Range;

/// One end of a [`Window`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// The lowest frequency.
    Low,
    /// The highest.
    High,
}

/// A range of frequencies, always inside [`Window::LOWEST`] to
/// [`Window::HIGHEST`] and never upside down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    /// The low edge in Hz.
    low: f32,
    /// The high edge in Hz.
    high: f32,
}

impl Window {
    /// The lowest edge, in Hz: where the bass band starts.
    pub const LOWEST: f32 = 20.0;
    /// The highest edge, in Hz: where the high band ends.
    pub const HIGHEST: f32 = 16_000.0;

    /// The window between two frequencies in Hz, in either order. One out of
    /// range is brought into it; one that is no number is that edge's
    /// default.
    pub fn new(low: f32, high: f32) -> Self {
        let plain = Self::default();
        let within = |hz: f32, odd: f32| {
            if hz.is_finite() {
                hz.clamp(Self::LOWEST, Self::HIGHEST)
            } else {
                odd
            }
        };
        let (low, high) = (within(low, plain.low), within(high, plain.high));
        Self {
            low: low.min(high),
            high: low.max(high),
        }
    }

    /// The low edge in Hz, as set.
    pub fn low(self) -> f32 {
        self.low
    }

    /// The high edge in Hz, as set.
    pub fn high(self) -> f32 {
        self.high
    }

    /// Where `hz` sits between the lowest and the highest, `0..=1`, by
    /// octaves.
    pub fn place(hz: f32) -> f32 {
        let place = (hz / Self::LOWEST).ln() / (Self::HIGHEST / Self::LOWEST).ln();
        if place.is_finite() {
            place.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// The frequency at `place`, the inverse of [`Self::place`].
    pub fn at(place: f32) -> f32 {
        let place = if place.is_finite() {
            place.clamp(0.0, 1.0)
        } else {
            0.0
        };
        (Self::LOWEST * (Self::HIGHEST / Self::LOWEST).powf(place))
            .clamp(Self::LOWEST, Self::HIGHEST)
    }

    /// The places of the low and the high edge.
    pub fn places(self) -> [f32; 2] {
        [Self::place(self.low), Self::place(self.high)]
    }

    /// The window with one edge put at `place`. An edge stops at the other
    /// one and does not push it.
    #[must_use]
    pub fn with_edge(self, edge: Edge, place: f32) -> Self {
        let hz = Self::at(place);
        match edge {
            Edge::Low => Self {
                low: hz.min(self.high),
                ..self
            },
            Edge::High => Self {
                high: hz.max(self.low),
                ..self
            },
        }
    }

    /// The window moved whole by `by` of the axis, as wide in octaves as it
    /// was; it stops when an edge reaches an end.
    #[must_use]
    pub fn moved(self, by: f32) -> Self {
        let [low, high] = self.places();
        if !by.is_finite() {
            return self;
        }
        let by = by.clamp(-low, 1.0 - high);
        Self::new(Self::at(low + by), Self::at(high + by))
    }

    /// The FFT bins read at `sample_rate`: those whose centre lies in the
    /// window, as for the bands, and when there is none the one nearest its
    /// middle. Never empty, and never past the last bin.
    pub fn bins(self, sample_rate: f32) -> Range<usize> {
        let bin_hz = sample_rate / FFT_LEN as f32;
        let top = FFT_LEN / 2;
        let start = ((self.low / bin_hz).ceil() as usize).max(1);
        let end = ((self.high / bin_hz).ceil() as usize).min(top + 1);
        if start < end {
            return start..end;
        }
        let middle = 0.5 * (self.low + self.high) / bin_hz;
        let bin = (middle.round() as usize).clamp(1, top);
        bin..bin + 1
    }

    /// The frequencies really heard at `sample_rate`: the outer edges of
    /// [`Self::bins`]. The edges as set when there is no analyser (a rate of
    /// 0).
    pub fn heard(self, sample_rate: f32) -> (f32, f32) {
        if !(sample_rate.is_finite() && sample_rate > 0.0) {
            return (self.low, self.high);
        }
        let bin_hz = sample_rate / FFT_LEN as f32;
        let bins = self.bins(sample_rate);
        (
            (bins.start as f32 - 0.5) * bin_hz,
            ((bins.end as f32 - 0.5) * bin_hz).min(0.5 * sample_rate),
        )
    }
}

impl Default for Window {
    /// The kick drum's: it is in nearly all music with a beat, so a control
    /// set to the window moves before anyone has touched the window.
    fn default() -> Self {
        Pick::Kick.window()
    }
}

/// The windows offered by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// The lowest octave and a half: sub bass.
    Sub,
    /// The body of a kick drum.
    Kick,
    /// The crack of a snare or a clap. Its body shares its frequencies with
    /// voices and basses.
    Snare,
    /// Where voices are understood, as a telephone carries them.
    Vocal,
    /// Hats and cymbals.
    Hats,
}

impl Pick {
    /// Every pick, lowest first.
    pub const ALL: [Self; 5] = [Self::Sub, Self::Kick, Self::Snare, Self::Vocal, Self::Hats];

    /// What a button calls it.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sub => "Sub",
            Self::Kick => "Kick",
            Self::Snare => "Snare",
            Self::Vocal => "Vocal",
            Self::Hats => "Hats",
        }
    }

    /// The window it sets.
    pub const fn window(self) -> Window {
        let (low, high) = match self {
            Self::Sub => (20.0, 60.0),
            Self::Kick => (40.0, 120.0),
            Self::Snare => (2_000.0, 5_000.0),
            Self::Vocal => (300.0, 3_400.0),
            Self::Hats => (7_000.0, 16_000.0),
        };
        Window { low, high }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_from_a_file_is_kept_in_range_and_the_right_way_up() {
        let wild = Window::new(-3.0, f32::NAN);
        assert_eq!(
            (wild.low(), wild.high()),
            (Window::LOWEST, Window::default().high()),
            "clamped, and the default for what is no number"
        );
        let turned = Window::new(500.0, 100.0);
        assert_eq!((turned.low(), turned.high()), (100.0, 500.0), "turned over");
        for pick in Pick::ALL {
            let window = pick.window();
            assert_eq!(
                Window::new(window.low(), window.high()),
                window,
                "{pick:?} is one a file can hold"
            );
        }
    }

    #[test]
    fn every_window_reads_at_least_one_bin_the_analyser_has() {
        for rate in [8_000.0_f32, 44_100.0, 48_000.0, 192_000.0] {
            for low in [20.0, 30.0, 50.0, 3_999.0, 15_990.0, 16_000.0] {
                for width in [0.0, 1.0, 30.0, 5_000.0] {
                    let window = Window::new(low, low + width);
                    let bins = window.bins(rate);
                    assert!(
                        bins.start >= 1 && bins.end > bins.start && bins.end <= FFT_LEN / 2 + 1,
                        "{window:?} at {rate}: {bins:?}"
                    );
                    let (from, to) = window.heard(rate);
                    assert!(
                        from < to && to <= 0.5 * rate,
                        "{window:?} at {rate} says it hears {from} to {to}"
                    );
                }
            }
        }
        // Between two bins, 46.9 and 70.3 Hz: the nearer is heard, and said.
        let (from, to) = Window::new(50.0, 51.0).heard(48_000.0);
        assert!(from < 46.9 && to > 46.9 && to - from < 24.0, "{from} {to}");
    }

    #[test]
    fn an_edge_stops_at_the_other_and_the_whole_keeps_its_width() {
        let window = Window::new(100.0, 1_000.0);
        let low = window.with_edge(Edge::Low, 1.0);
        assert_eq!((low.low(), low.high()), (1_000.0, 1_000.0), "not past it");
        let high = window.with_edge(Edge::High, 0.0);
        assert_eq!((high.low(), high.high()), (100.0, 100.0), "nor below it");

        let up = window.moved(0.1);
        assert!(
            (up.high() / up.low() - 10.0).abs() < 0.01 && up.low() > 150.0,
            "{up:?}"
        );
        let end = window.moved(5.0);
        assert!(
            (end.high() - Window::HIGHEST).abs() < 1.0
                && (end.high() / end.low() - 10.0).abs() < 0.01,
            "as wide at the end: {end:?}"
        );
    }

    #[test]
    fn a_place_goes_there_and_back() {
        for hz in [20.0, 55.0, 440.0, 16_000.0] {
            let back = Window::at(Window::place(hz));
            assert!((back / hz - 1.0).abs() < 1e-3, "{hz} came back as {back}");
        }
        assert_eq!(Window::place(f32::NAN), 0.0, "nonsense is the low end");
    }
}

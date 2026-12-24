// ============================================================================
// Module:       strobe_audio::frame
// Description:  The analyser's output: one AudioFrame holding every SSF scalar
//               and the data behind the spectrum, level-trail and Shadertoy
//               textures, plus the Layout that sizes them.
//
// Dependencies: strobe-scene (the audio uniform names and silent values)
// ============================================================================

//! What the analyser hands to the renderer.
//!
//! An [`AudioFrame`] is plain data: the render thread copies or uploads it
//! and never touches analyser internals. Its textures are sized by a
//! [`Layout`], not by constants baked into the shapes. The exact texel
//! layout real Synesthesia scenes expect is still unverified (see
//! `docs/OPEN_QUESTIONS.md`), so texture width is a setting and the
//! meaning of a texel's channel is documented here and nowhere else.

use crate::pulse::Pulse;
use strobe_scene::audio::{SCALARS, silent_value};

/// How wide each texture is, and how much time the level trail covers.
///
/// The spectrum's default is Synesthesia's 1024 texels, one per FFT bin
/// below Nyquist (D269); the others are the widths the design plan names.
/// Nothing downstream assumes them: a frame's vectors carry their own
/// lengths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// Texels in `syn_Spectrum`.
    pub spectrum_len: usize,
    /// Texels in `syn_LevelTrail`.
    pub trail_len: usize,
    /// Seconds of history the whole level trail spans.
    pub trail_seconds: f32,
    /// Columns of the Shadertoy audio texture (two rows: spectrum, wave).
    pub shadertoy_width: usize,
}

impl Layout {
    /// The narrowest texture accepted. Below this the smoothing kernels
    /// have nothing to work with.
    pub const MIN_LEN: usize = 8;
    /// The widest texture accepted: the FFT has 1024 distinct bins, so
    /// more texels than that only repeat data.
    pub const MAX_LEN: usize = 2048;

    /// This layout with every size forced into the accepted range.
    pub fn clamped(self) -> Self {
        let clamp = |n: usize| n.clamp(Self::MIN_LEN, Self::MAX_LEN);
        let seconds = if self.trail_seconds.is_finite() {
            self.trail_seconds.clamp(0.5, 60.0)
        } else {
            Self::default().trail_seconds
        };
        Self {
            spectrum_len: clamp(self.spectrum_len),
            trail_len: clamp(self.trail_len),
            trail_seconds: seconds,
            shadertoy_width: clamp(self.shadertoy_width),
        }
    }
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            spectrum_len: 1024,
            trail_len: 256,
            trail_seconds: 4.0,
            shadertoy_width: 512,
        }
    }
}

/// One snapshot of the analysis, ready for the shader.
///
/// All storage is allocated once, in [`AudioFrame::silent`]. The analyser
/// overwrites it in place, so a frame's vectors never grow or move.
/// `Clone` is written out so that `clone_from` copies into the existing
/// vectors: a derived `clone_from` is `*self = source.clone()`, which
/// allocated three vectors on the render thread every frame.
#[derive(Debug, PartialEq)]
pub struct AudioFrame {
    /// One value per name in [`SCALARS`], in the same order.
    pub scalars: Vec<f32>,
    /// `syn_Spectrum`, one `[r, g, b, a]` per texel, `layout.spectrum_len`
    /// long, all 0..1.
    ///
    /// - `r` raw FFT: linear frequency, 0 Hz to Nyquist, peak per texel,
    ///   fixed decibel scale (-100 dB to -20 dB mapped to 0..1).
    /// - `g` juiced: log frequency from 30 Hz to 16 kHz, high-boosted
    ///   3 dB per octave above 250 Hz, smoothed across texels and in time.
    /// - `b` smooth: the juiced curve blurred to a few broad humps.
    /// - `a` waveform: the latest samples, 0.5 at zero, 0 and 1 at full
    ///   scale.
    pub spectrum: Vec<[f32; 4]>,
    /// `syn_LevelTrail`, `layout.trail_len` long. Index 0 is now, higher
    /// indices are older. Channels: whole, bass, mid (mean of Mid and
    /// MidHigh), high.
    pub level_trail: Vec<[f32; 4]>,
    /// The Shadertoy audio texture as `2 * shadertoy_width` bytes of R8:
    /// row 0 is the spectrum in the browser analyser's decibel mapping,
    /// row 1 is the waveform with 128 at zero.
    pub shadertoy: Vec<u8>,
    /// The latest hop's RMS of the whole signal and of the bass band,
    /// **not** normalised to a recent peak, 0 when no audio arrives. The
    /// scalars adapt to the music within seconds, which would lift a long
    /// breakdown back up; song-structure events compare these raw values
    /// with their own averages instead (`events`, D226). Not a uniform.
    pub energy: [f32; 2],
    /// The frequency window's level and its hits, each 0..1 and made as
    /// `syn_BassLevel` and `syn_BassHits` are (D1330). Not a uniform.
    pub window: [f32; 2],
    /// The beat grid's position in beats since it started: continuous, it
    /// follows the tempo and is nudged toward the detected beats, and its
    /// integer part steps once per beat (D1128). The playlist clock counts
    /// bars on it. Unlike `syn_BeatTime`, which counts the bass hits the
    /// beat picker found, it does not skip a beat a syncopated drum
    /// pattern leaves silent. Not a uniform.
    pub grid_beats: f64,
    /// The downbeat: `[offset, confidence]`, where a bar starts when
    /// `grid_beats` reaches `4n + offset`, and confidence is 0 to 1.
    /// Confidence 0 means no estimate; bars are then counted from the
    /// grid's zero (`downbeat`, D233, D1128). Not a uniform.
    pub downbeat: [f32; 2],
    /// Whether something is playing, rather than an empty room or nothing
    /// at all (D1227). Not a uniform.
    pub playing: bool,
    /// Where the beat is, when the tempo is sure (D1232). In the analyser's
    /// own count: a grid carried across a change of source leaves it be.
    /// Not a uniform.
    pub pulse: Option<Pulse>,
    /// How many times the input was opened: a gap in the sound as this
    /// changes is the device's (D1232). Not a uniform.
    pub inputs: u32,
    /// The analyser's sample rate in Hz, or 0 when no analyser made this
    /// frame (the synthetic track). Shadertoy's `iSampleRate` (I-09). Not a
    /// uniform of its own.
    pub sample_rate: f32,
}

impl Clone for AudioFrame {
    fn clone(&self) -> Self {
        Self {
            scalars: self.scalars.clone(),
            spectrum: self.spectrum.clone(),
            level_trail: self.level_trail.clone(),
            shadertoy: self.shadertoy.clone(),
            energy: self.energy,
            window: self.window,
            grid_beats: self.grid_beats,
            downbeat: self.downbeat,
            playing: self.playing,
            pulse: self.pulse,
            inputs: self.inputs,
            sample_rate: self.sample_rate,
        }
    }

    /// Copies `source` into this frame's own vectors; allocation-free when
    /// the sizes match, which they do for frames of one layout.
    fn clone_from(&mut self, source: &Self) {
        self.scalars.clone_from(&source.scalars);
        self.spectrum.clone_from(&source.spectrum);
        self.level_trail.clone_from(&source.level_trail);
        self.shadertoy.clone_from(&source.shadertoy);
        self.energy = source.energy;
        self.window = source.window;
        self.grid_beats = source.grid_beats;
        self.downbeat = source.downbeat;
        self.playing = source.playing;
        self.pulse = source.pulse;
        self.inputs = source.inputs;
        self.sample_rate = source.sample_rate;
    }
}

/// One frame, as the detectors of what happens in the music hear it
/// ([`AudioFrame::heard`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct Heard {
    /// The raw RMS of the whole signal and of the bass.
    pub energy: [f32; 2],
    /// Where the beat is.
    pub pulse: Option<Pulse>,
    /// How many times the input was opened.
    pub inputs: u32,
}

impl AudioFrame {
    /// A frame at silence, sized by `layout`.
    pub fn silent(layout: Layout) -> Self {
        let layout = layout.clamped();
        Self {
            scalars: SCALARS.iter().map(|name| silent_value(name)).collect(),
            spectrum: vec![[0.0, 0.0, 0.0, 0.5]; layout.spectrum_len],
            level_trail: vec![[0.0; 4]; layout.trail_len],
            shadertoy: [
                vec![0; layout.shadertoy_width],
                vec![128; layout.shadertoy_width],
            ]
            .concat(),
            energy: [0.0; 2],
            window: [0.0; 2],
            grid_beats: 0.0,
            downbeat: [0.0; 2],
            playing: false,
            pulse: None,
            inputs: 0,
            sample_rate: 0.0,
        }
    }

    /// Makes this the frame of a source that hears nothing, in place:
    /// [`Self::silent`] without allocating, unless a texture was emptied.
    pub fn quiet(&mut self) {
        for (value, name) in self.scalars.iter_mut().zip(SCALARS) {
            *value = silent_value(name);
        }
        self.spectrum.fill([0.0, 0.0, 0.0, 0.5]);
        self.level_trail.fill([0.0; 4]);
        let width = self.shadertoy.len() / 2;
        for (index, byte) in self.shadertoy.iter_mut().enumerate() {
            *byte = if index < width { 0 } else { 128 };
        }
        self.energy = [0.0; 2];
        self.window = [0.0; 2];
        self.grid_beats = 0.0;
        self.downbeat = [0.0; 2];
        self.playing = false;
        self.pulse = None;
        self.sample_rate = 0.0;
    }

    /// What the detectors of drops, breakdowns and new songs listen to: the
    /// sound while something plays, and silence while nothing does, so people
    /// talking are no breakdown (D1227).
    pub fn heard(&self) -> Heard {
        Heard {
            energy: if self.playing { self.energy } else { [0.0; 2] },
            pulse: self.pulse,
            inputs: self.inputs,
        }
    }

    /// The value of the scalar called `name`, if there is one.
    pub fn scalar(&self, name: &str) -> Option<f32> {
        let index = SCALARS.iter().position(|candidate| *candidate == name)?;
        self.scalars.get(index).copied()
    }

    /// Columns of the Shadertoy texture (half its length: two rows).
    pub fn shadertoy_width(&self) -> usize {
        self.shadertoy.len() / 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_frame_holds_the_scene_crates_silent_values() {
        let frame = AudioFrame::silent(Layout::default());
        assert_eq!(frame.scalars.len(), SCALARS.len(), "one slot per scalar");
        assert_eq!(
            frame.scalar("syn_BPM"),
            Some(120.0),
            "silence reads 120 BPM"
        );
        assert_eq!(frame.scalar("syn_Level"), Some(0.0), "and zero level");
        assert_eq!(frame.scalar("syn_Nope"), None, "unknown names are None");
    }

    #[test]
    fn layout_is_clamped_into_range() {
        let layout = Layout {
            spectrum_len: 1,
            trail_len: 1_000_000,
            trail_seconds: f32::NAN,
            shadertoy_width: 512,
        }
        .clamped();
        assert_eq!(layout.spectrum_len, Layout::MIN_LEN, "too small is raised");
        assert_eq!(layout.trail_len, Layout::MAX_LEN, "too large is lowered");
        assert!(layout.trail_seconds.is_finite(), "NaN seconds are replaced");
    }

    #[test]
    fn frame_sizes_follow_the_layout() {
        let frame = AudioFrame::silent(Layout {
            spectrum_len: 64,
            trail_len: 32,
            trail_seconds: 2.0,
            shadertoy_width: 128,
        });
        assert_eq!(frame.spectrum.len(), 64, "spectrum width is configurable");
        assert_eq!(frame.level_trail.len(), 32, "trail width is configurable");
        assert_eq!(frame.shadertoy.len(), 256, "two rows of 128");
        assert_eq!(frame.shadertoy_width(), 128, "width reads back");
    }

    #[test]
    fn clone_from_reuses_the_destination_buffers() {
        // The render thread copies the latest frame into one it keeps
        // (`Capture::snapshot_into`) every frame; that copy must not
        // allocate.
        let mut source = AudioFrame::silent(Layout::default());
        source.scalars.fill(0.25);
        source.spectrum.fill([0.5; 4]);
        source.level_trail.fill([0.75; 4]);
        source.shadertoy.fill(7);
        source.energy = [0.1, 0.2];
        source.window = [0.3, 0.4];
        source.downbeat = [2.0, 0.5];
        let mut destination = AudioFrame::silent(Layout::default());
        let before = (
            destination.scalars.as_ptr(),
            destination.spectrum.as_ptr(),
            destination.level_trail.as_ptr(),
            destination.shadertoy.as_ptr(),
        );
        destination.clone_from(&source);
        let after = (
            destination.scalars.as_ptr(),
            destination.spectrum.as_ptr(),
            destination.level_trail.as_ptr(),
            destination.shadertoy.as_ptr(),
        );
        assert_eq!(before, after, "clone_from reallocated the frame's buffers");
        assert_eq!(destination, source, "clone_from copies every field");
    }
}

// ============================================================================
// Module:       strobe_audio::analyzer
// Description:  The deterministic analysis engine: mono samples in, one
//               AudioFrame of SSF uniforms and texture data out.
//
// Dependencies: realfft; strobe-scene (SCALARS); sibling modules bands,
//               frame, onset, signal, smoothing, spectrum, tempo
// ============================================================================

//! The analyser.
//!
//! Pure DSP: no I/O, no threads, no clock. Feed it mono samples with
//! [`Analyzer::push`] and advance it with [`Analyzer::analyze`]. Given the
//! same samples and the same sequence of `dt`s it produces the same bits,
//! which is what makes the offline tuning harness and the tests possible.
//!
//! # Two clocks
//!
//! Analysis runs on *audio time*: every 512 samples, one hop, the newest
//! 2048 samples are windowed and transformed, and the band, flux, onset and
//! tempo trackers update with the hop's duration (`512 / sample_rate`).
//! Presentation runs on the caller's `dt`: levels glide, hits decay, clocks
//! integrate and the beat grid advances by the seconds the caller says
//! passed. A hop's results wait as *targets* until the next
//! [`Analyzer::analyze`], which keeps the peak of any hit that arrived
//! between two calls so a slow render loop cannot miss a kick. The upshot
//! is frame-rate independence: smoothing is `1 - exp(-dt / tau)`, so 30 and
//! 60 calls a second settle to the same values.
//!
//! # No allocation per call
//!
//! Everything [`Analyzer::analyze`] touches is allocated in
//! [`Analyzer::with_layout`]: the FFT buffers, the history ring, the
//! spectrum scratch, the trail ring, the output frame. The per-call path
//! only indexes into them, which is why it returns a reference to the
//! analyser's own frame rather than a new one. The `frame_storage_is_stable`
//! test checks that the frame's buffers never move or grow.

use std::f32::consts::TAU;
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

use crate::bands::{BAND_COUNT, Band, BandLayout};
use crate::clockgrid::ClockGrid;
use crate::downbeat::{BANDS, Downbeat};
use crate::frame::{AudioFrame, Layout};
use crate::onset::BeatPicker;
use crate::pulse::Pulse;
use crate::response::{Response, RoomNoise};
use crate::room::Room;
use crate::signal::Signal;
use crate::smoothing::{DcBlocker, Follower, Logistic, PeakTracker, blend, decay};
use crate::spectrum::Spectra;
use crate::tempo::{BPM_DEFAULT, BeatGrid, Tempo, TempoReading};
use crate::window::Window;

/// FFT size: 2048 points is 43 ms at 48 kHz, enough to resolve a kick's
/// pitch from the bass band's bins (23 Hz apart) yet short enough to catch
/// a drum hit.
pub const FFT_LEN: usize = 2048;

/// Samples between transforms: a quarter of the window, so each transform
/// overlaps the last by 75% and onsets are located to about 11 ms.
pub const HOP: usize = 512;

/// Channels the per-channel families carry: the whole spectrum, then the
/// four bands, then the operator's frequency window (D1330). The window is
/// measured and smoothed as a band is, and nothing else reads it: the whole
/// is summed from the four bands.
const CHANNELS: usize = BAND_COUNT + 2;

/// The frequency window's channel.
const WINDOW: usize = BAND_COUNT + 1;

/// Samples of input history kept. A power of two so indexing is a mask.
/// Large enough that a caller who falls 0.3 s behind (at 48 kHz) still has
/// every sample the pending hops need.
const HISTORY_LEN: usize = 16_384;

/// Mask for indexing the history ring.
const HISTORY_MASK: usize = HISTORY_LEN - 1;

/// Samples of the latest waveform the textures draw from.
const WAVE_LEN: usize = 1024;

/// Scales an FFT bin so that a full-scale sine reads 1.0 at its peak bin:
/// the Hann window's coherent gain is `FFT_LEN / 2`, and a real sine puts
/// half its amplitude in the positive-frequency bin.
const MAG_SCALE: f32 = 4.0 / FFT_LEN as f32;

/// The Shadertoy slice's Blackman magnitudes, on [`MAG_SCALE`]'s footing:
/// Blackman's coherent gain is 0.42 of the window's length where Hann's is
/// 0.5, so this keeps a sine's peak bin where the Hann spectrum puts it and
/// changes only the shape (the leakage), not the level.
const BLACKMAN_SCALE: f32 = MAG_SCALE * 0.5 / 0.42;

/// The longest `dt` honoured. A stalled caller must not make clocks leap or
/// followers snap on resuming.
const MAX_DT: f32 = 0.25;

/// RMS below this is never amplified to full scale by normalisation
/// (about -60 dBFS).
const RMS_FLOOR: f32 = 1.0e-3;

/// Spectral flux below this is never amplified to a full hit: the summed
/// magnitude rise of a -54 dBFS sine.
const FLUX_FLOOR: f32 = 2.0e-3;

/// Seconds for the running RMS maximum to forget a loud passage.
const RMS_PEAK_TAU: f32 = 10.0;

/// How loud the song is, beside its latest peak (D1228): a maximum that
/// forgets in [`SONG_PEAK_TAU`] seconds, followed over [`SONG_RISE`] on the
/// way up, so one bang is not the song, and over [`SONG_FALL`] on the way
/// down, so a breakdown stays quieter than the drop after it.
const SONG_PEAK_TAU: f32 = 2.0;
/// See [`SONG_PEAK_TAU`].
const SONG_RISE: f32 = 6.0;
/// See [`SONG_PEAK_TAU`].
const SONG_FALL: f32 = 45.0;

/// Seconds for the running flux maximum to forget a loud transient.
const FLUX_PEAK_TAU: f32 = 6.0;

/// Seconds after the frequency window moved in which its channel forgets
/// quickly, over [`WINDOW_FORGET`]: what was loud where it was says nothing
/// about where it is, and at the usual pace a window moved from a kick to
/// the hats would read next to nothing for most of a minute (D1330).
const WINDOW_SETTLE: f32 = 2.5;
/// See [`WINDOW_SETTLE`].
const WINDOW_FORGET: f32 = 0.3;

/// Seconds over which average flux is tracked. Hits are measured above it,
/// so steady-state flicker does not read as percussion.
const FLUX_AVG_TAU: f32 = 0.5;

/// Whole-spectrum RMS above which the room counts as not silent
/// (about -66 dBFS).
const ACTIVE_RMS: f32 = 5.0e-4;

/// Seconds of quiet before the music is considered to have stopped.
const SILENCE_HOLD: f32 = 2.5;

/// Seconds without a single new hop before the input is considered
/// stalled and the targets fall to zero.
const STARVE_AFTER: f32 = 0.3;

/// `syn_OnBeat` fall time constant: "quickly falls back to zero".
const ONBEAT_TAU: f32 = 0.07;

/// Presence averaging time constant; an exponential average with this
/// constant behaves like a window of about twice as long, ~4 s.
const PRESENCE_TAU: f32 = 2.0;

/// How strongly hits push the time clocks beyond what level alone does,
/// so a kick makes `syn_BassTime` surge.
const HIT_TIME_BOOST: f32 = 2.0;

/// Gain of the convex clock: at full level it runs this many times real
/// time, and at half level an eighth of that.
const CURVED_TIME_GAIN: f32 = 4.0;

/// The fine profile's lowest and highest frequency, in Hz (D1129).
const FINE_LOW_HZ: f32 = 45.0;
const FINE_HIGH_HZ: f32 = 3000.0;

/// Weights of each band's hit strength in the tempo envelope. Bass leads;
/// highs are left out so a hat pattern at 8th or 16th notes does not pull
/// the estimate to double time.
const ONSET_WEIGHTS: [f32; BAND_COUNT] = [0.6, 0.3, 0.1, 0.0];

/// Weights of each band's hit strength in the clock grid's phase: bass,
/// mid and mid-high in that order, the highs not at all, since a hat falls
/// off the beat as often as on it (D1128).
const CLOCK_ONSET_WEIGHTS: [f32; BAND_COUNT] = [0.5, 0.3, 0.2, 0.0];

/// Seconds between a real onset and its detection.
const CLOCK_LATENCY: f32 = 0.03;

/// The published tempo confidence below which the beat grid is not fed to
/// the downbeat estimate: the grid is still finding the beat.
const DOWNBEAT_MIN_TEMPO_CONFIDENCE: f32 = 0.3;

/// How far the published tempo may wander, as a share, while the grid has
/// lost the music before the downbeat estimate is given up on.
const DOWNBEAT_TEMPO_DRIFT: f32 = 0.03;

/// Tempo smoothing time constant for the published BPM.
const BPM_TAU: f32 = 0.4;
/// Confidence smoothing time constant.
const CONFIDENCE_TAU: f32 = 0.8;

/// Time constant of the gate that fades beat oscillators in and out as
/// music starts and stops.
const GATE_TAU: f32 = 0.3;

/// `syn_FadeInOut` rise and fall time constants.
const FADE_RISE: f32 = 2.5;
/// See [`FADE_RISE`].
const FADE_FALL: f32 = 4.0;

/// `syn_Intensity` rise and fall time constants: it accumulates over tens
/// of seconds.
const INTENSITY_RISE: f32 = 12.0;
/// See [`INTENSITY_RISE`].
const INTENSITY_FALL: f32 = 25.0;

/// Steepness of the exponential jump in `syn_BPMTwitcher`'s fractional part.
const TWITCH_SHARPNESS: f32 = 6.0;

/// Largest manual gain accepted for reactivity and audio speed.
const MAX_GAIN: f32 = 4.0;

/// Hit strengths and levels a hop leaves for the next [`Analyzer::analyze`].
#[derive(Clone, Copy, Debug, Default)]
struct Pending {
    /// Normalised RMS per channel, from the latest hop.
    level: [f32; CHANNELS],
    /// Hit strength per channel: the peak over hops since the last analyze.
    hit: [f32; CHANNELS],
    /// Beats detected since the last analyze.
    beats: u32,
    /// Raw RMS of the whole signal and the bass band, from the latest hop.
    energy: [f32; 2],
}

/// The audio analyser.
pub struct Analyzer {
    /// Input rate in Hz.
    sample_rate: f32,
    /// Seconds per hop.
    hop_dt: f32,
    /// Texture sizes.
    layout: Layout,
    /// Band edges as bin ranges at this sample rate.
    bands: BandLayout,
    /// The operator's frequency window, the bins it covers at this sample
    /// rate, and the seconds left of [`WINDOW_SETTLE`].
    window_set: Window,
    window_bins: std::ops::Range<usize>,
    window_settling: f32,

    /// Newest input samples, indexed by absolute position masked.
    history: Vec<f32>,
    /// Total samples pushed.
    written: u64,
    /// Total samples covered by hops processed so far.
    hop_end: u64,
    /// Removes a constant input offset before anything measures it.
    dc: DcBlocker,

    /// Forward transform plan.
    fft: Arc<dyn RealToComplex<f32>>,
    /// Hann window, periodic.
    window: Vec<f32>,
    /// Transform input; the transform uses it as scratch.
    fft_in: Vec<f32>,
    /// Transform output.
    fft_out: Vec<Complex<f32>>,
    /// Transform scratch.
    fft_scratch: Vec<Complex<f32>>,
    /// This hop's magnitudes.
    magnitude: Vec<f32>,
    /// The fine profile of the latest hop (D1129), and the FFT bin each of
    /// its groups starts at.
    fine: [f32; BANDS],
    fine_edges: [usize; BANDS + 1],
    /// This hop's magnitudes under a Blackman window, as the browser's
    /// `AnalyserNode` takes them, for the Shadertoy slice (R26).
    blackman: Vec<f32>,
    /// The previous hop's magnitudes.
    previous_magnitude: Vec<f32>,
    /// The latest waveform samples.
    wave: Vec<f32>,
    /// All-zero magnitudes: what the textures are built from while the
    /// input is stalled, so they fall dark instead of holding the last hop.
    silent_magnitude: Vec<f32>,

    /// Running RMS maximum per channel.
    rms_peak: [PeakTracker; CHANNELS],
    /// How loud the song is per channel: a short maximum and what follows it.
    song_peak: [PeakTracker; CHANNELS],
    song: [Follower; CHANNELS],
    /// Whether the input may hear a room, and not only music.
    microphone: bool,
    /// Whether anything is playing, or this is an empty room (D1227).
    room: Room,
    playing: bool,
    /// Running flux maximum per channel.
    flux_peak: [PeakTracker; CHANNELS],
    /// Running flux average per channel.
    flux_average: [f32; CHANNELS],
    /// What the hops have left for the output stage.
    pending: Pending,
    /// Bass-onset peak picker.
    picker: BeatPicker,
    /// Tempo tracking.
    tempo: Tempo,
    /// Seconds since the input was last above the activity threshold.
    quiet_for: f32,
    /// Seconds without any sound at all, music or not. The tempo is
    /// listened for until then: a beat is one sign of music (D1227).
    mute_for: f32,
    /// How many times the input was opened.
    inputs: u32,
    /// Whether anything above the threshold has ever been heard.
    ever_heard: bool,
    /// Seconds since a hop was last processed.
    starved: f32,

    /// Smoothed levels, before reactivity.
    level: [Follower; CHANNELS],
    /// Decaying hits, before reactivity.
    hit: [f32; CHANNELS],
    /// Final levels after reactivity.
    out_level: [f32; CHANNELS],
    /// Final hits after reactivity.
    out_hit: [f32; CHANNELS],
    /// Presence per channel.
    presence: [f32; CHANNELS],
    /// Level-driven clocks per channel, in f64 so hours of accumulation
    /// keep their precision.
    times: [f64; CHANNELS],
    /// The convex clock.
    curved: f64,
    /// `syn_OnBeat`.
    on_beat: f32,
    /// Beats counted.
    beat_count: u64,
    /// Toggle state and its smoothed value.
    toggled: bool,
    /// `syn_ToggleOnBeat`.
    toggle: Logistic,
    /// `syn_RandomOnBeat`.
    random: Logistic,
    /// Random generator state; xorshift32, never zero.
    rng: u32,
    /// Beat-locked phase.
    grid: BeatGrid,
    /// The grid the playlist clock counts bars on (D1128).
    clock_grid: ClockGrid,
    /// Which clock-grid beat starts a bar (D233).
    downbeat: Downbeat,
    /// Whether hops feed the downbeat estimate (the grid is following).
    downbeat_live: bool,
    /// The published tempo while the grid last followed the music, or 0 once
    /// the estimate has been given up on (D1124).
    downbeat_tempo: f32,
    /// Hops run so far in this `analyze` call, to place each hop on the
    /// grid between frames.
    frame_hops: u32,
    /// Published tempo.
    bpm: f32,
    /// Published confidence.
    confidence: Follower,
    /// 0 in silence, 1 with music; fades the beat oscillators.
    gate: f32,
    /// `syn_FadeInOut`.
    fade: Follower,
    /// `syn_Intensity`.
    intensity: Follower,

    /// Gain on levels and hits.
    reactivity: f32,
    /// The operator's settings for levels and hits (D1230).
    response: Response,
    /// Gain on the time clocks.
    audio_speed: f32,

    /// Level history ring, newest at `trail_head`.
    trail: Vec<[f32; 4]>,
    /// Index of the newest trail entry.
    trail_head: usize,
    /// Seconds accrued toward the next trail entry.
    trail_accrued: f32,

    /// Spectrum texture builder.
    spectra: Spectra,
    /// How to fill each scalar slot.
    signals: Vec<Signal>,
    /// The output.
    frame: AudioFrame,
}

impl Analyzer {
    /// An analyser for mono audio at `sample_rate`, with default texture
    /// sizes.
    pub fn new(sample_rate: u32) -> Self {
        Self::with_layout(sample_rate, Layout::default())
    }

    /// An analyser with explicit texture sizes. The sample rate is clamped
    /// to 8 kHz-192 kHz.
    pub fn with_layout(sample_rate: u32, layout: Layout) -> Self {
        let layout = layout.clamped();
        let sample_rate = sample_rate.clamp(8_000, 192_000) as f32;
        let hop_dt = HOP as f32 / sample_rate;
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_LEN);
        let window = (0..FFT_LEN)
            .map(|i| 0.5 - 0.5 * (TAU * i as f32 / FFT_LEN as f32).cos())
            .collect();
        let bins = FFT_LEN / 2 + 1;
        Self {
            sample_rate,
            hop_dt,
            layout,
            bands: BandLayout::new(sample_rate, FFT_LEN),
            window_set: Window::default(),
            window_bins: Window::default().bins(sample_rate),
            window_settling: 0.0,
            history: vec![0.0; HISTORY_LEN],
            written: 0,
            hop_end: 0,
            dc: DcBlocker::new(sample_rate),
            fft_in: fft.make_input_vec(),
            fft_out: fft.make_output_vec(),
            fft_scratch: fft.make_scratch_vec(),
            fft,
            window,
            magnitude: vec![0.0; bins],
            fine: [0.0; BANDS],
            fine_edges: fine_edges(sample_rate),
            blackman: vec![0.0; bins],
            previous_magnitude: vec![0.0; bins],
            wave: vec![0.0; WAVE_LEN],
            silent_magnitude: vec![0.0; bins],
            rms_peak: [PeakTracker::new(RMS_FLOOR); CHANNELS],
            song_peak: [PeakTracker::new(RMS_FLOOR); CHANNELS],
            song: [Follower::default(); CHANNELS],
            microphone: true,
            room: Room::new(bins),
            playing: false,
            flux_peak: [PeakTracker::new(FLUX_FLOOR); CHANNELS],
            flux_average: [0.0; CHANNELS],
            pending: Pending::default(),
            picker: BeatPicker::new(),
            tempo: Tempo::new(1.0 / hop_dt),
            quiet_for: 0.0,
            mute_for: SILENCE_HOLD,
            inputs: 0,
            ever_heard: false,
            starved: 0.0,
            level: [Follower::default(); CHANNELS],
            hit: [0.0; CHANNELS],
            out_level: [0.0; CHANNELS],
            out_hit: [0.0; CHANNELS],
            presence: [0.0; CHANNELS],
            times: [0.0; CHANNELS],
            curved: 0.0,
            on_beat: 0.0,
            beat_count: 0,
            toggled: false,
            toggle: Logistic::at(0.0),
            random: Logistic::at(0.0),
            rng: 0x9E37_79B9,
            grid: BeatGrid::default(),
            clock_grid: ClockGrid::default(),
            downbeat: Downbeat::new(),
            downbeat_live: false,
            downbeat_tempo: 0.0,
            frame_hops: 0,
            bpm: BPM_DEFAULT,
            confidence: Follower::default(),
            gate: 0.0,
            fade: Follower::default(),
            intensity: Follower::default(),
            response: Response::default(),
            reactivity: 1.0,
            audio_speed: 1.0,
            trail: vec![[0.0; 4]; layout.trail_len],
            trail_head: 0,
            trail_accrued: 0.0,
            spectra: Spectra::new(layout, sample_rate, bins),
            signals: Signal::all(),
            frame: AudioFrame::silent(layout),
        }
    }

    /// The input sample rate in Hz.
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Reads input at `sample_rate` from now on (a device reopened at
    /// another rate), clamped like [`Analyzer::with_layout`]'s.
    ///
    /// Only what is measured in samples starts over: the input history,
    /// the band edges, the tempo estimator's envelope and the spectrum
    /// spans. Everything a scene or the operator sees carries on: the
    /// clocks, the beat counter and grid, levels, presence, the tracked
    /// tempo and a tapped or nudged one (D328). The same rate does nothing.
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sample_rate = sample_rate.clamp(8_000, 192_000) as f32;
        if sample_rate == self.sample_rate {
            return;
        }
        let bins = self.magnitude.len();
        self.sample_rate = sample_rate;
        self.hop_dt = HOP as f32 / sample_rate;
        self.bands = BandLayout::new(sample_rate, FFT_LEN);
        self.window_bins = self.window_set.bins(sample_rate);
        self.fine_edges = fine_edges(sample_rate);
        self.history.fill(0.0);
        self.written = 0;
        self.hop_end = 0;
        self.dc = DcBlocker::new(sample_rate);
        self.magnitude.fill(0.0);
        self.blackman.fill(0.0);
        self.previous_magnitude.fill(0.0);
        self.tempo.set_rate(1.0 / self.hop_dt);
        self.spectra = Spectra::new(self.layout, sample_rate, bins);
    }

    /// Forgets the loudness the levels are measured against (P-18, D913), for
    /// a source that may be much quieter or louder than the last: the
    /// level and onset normalisers start again from their floors, so the
    /// first beats of the new source read full scale instead of a tenth.
    /// Whether anything plays there is heard anew too (D1227): the step from
    /// one source to the other is no music, and the last one's beat is not
    /// this one's. The clocks, the beat grid and the tempo are untouched
    /// (D328).
    pub fn rebase_gain(&mut self) {
        self.room.forget();
        self.playing = false;
        self.tempo.set_rate(1.0 / self.hop_dt);
        self.tempo.silence();
        self.rms_peak = [PeakTracker::new(RMS_FLOOR); CHANNELS];
        self.song_peak = [PeakTracker::new(RMS_FLOOR); CHANNELS];
        self.song = [Follower::default(); CHANNELS];
        self.flux_peak = [PeakTracker::new(FLUX_FLOOR); CHANNELS];
    }

    /// Says that the input was opened anew, the same device or another: a
    /// gap in the sound here is the device's and not the music's (D1232).
    pub fn input_opened(&mut self) {
        self.inputs = self.inputs.wrapping_add(1);
    }

    /// The texture sizes this analyser produces.
    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// The most recent frame, without advancing anything.
    pub fn frame(&self) -> &AudioFrame {
        &self.frame
    }

    /// Appends mono samples. Never blocks, never allocates. Non-finite
    /// samples count as silence, and magnitudes above 8 are clipped so one
    /// bad driver value cannot poison the normalisers. A constant offset is
    /// removed (a 10 Hz high-pass, D327): it is not sound, and it would
    /// read as bass.
    ///
    /// If more than about 0.3 s of samples are pushed without an
    /// [`Analyzer::analyze`], the oldest are skipped rather than queued
    /// without bound.
    pub fn push(&mut self, samples: &[f32]) {
        for sample in samples {
            let finite = if sample.is_finite() {
                sample.clamp(-8.0, 8.0)
            } else {
                0.0
            };
            let clean = self.dc.step(finite).clamp(-8.0, 8.0);
            let slot = (self.written as usize) & HISTORY_MASK;
            if let Some(cell) = self.history.get_mut(slot) {
                *cell = clean;
            }
            self.written += 1;
        }
    }

    /// Sets the gain on levels and hits. 1.0 is neutral; clamped to 0..4.
    /// Non-finite values are ignored.
    pub fn set_reactivity(&mut self, gain: f32) {
        if gain.is_finite() {
            self.reactivity = gain.clamp(0.0, MAX_GAIN);
        }
    }

    /// Sets how levels and hits answer what is heard (D1230).
    pub fn set_response(&mut self, response: Response) {
        self.response = response.clamped();
    }

    /// Sets the frequency window (D1330). The same one again does nothing.
    pub fn set_window(&mut self, window: Window) {
        if window == self.window_set {
            return;
        }
        self.window_set = window;
        let bins = window.bins(self.sample_rate);
        // A move that stays in the same bins is heard as no move.
        if bins != self.window_bins {
            self.window_bins = bins;
            self.window_settling = WINDOW_SETTLE;
        }
    }

    /// Says whether the input may hear a room. What the computer itself
    /// plays cannot, and all of it counts as sound (D1227).
    pub fn set_microphone(&mut self, microphone: bool) {
        self.microphone = microphone;
    }

    /// The gain on levels and hits.
    pub fn reactivity(&self) -> f32 {
        self.reactivity
    }

    /// Sets the gain on the time clocks. 1.0 is neutral; clamped to 0..4.
    /// Non-finite values are ignored.
    pub fn set_audio_speed(&mut self, gain: f32) {
        if gain.is_finite() {
            self.audio_speed = gain.clamp(0.0, MAX_GAIN);
        }
    }

    /// The gain on the time clocks.
    pub fn audio_speed(&self) -> f32 {
        self.audio_speed
    }

    /// Registers a tap at `now` seconds on any monotonic clock the caller
    /// likes. Two or more taps in a row set the tempo manually; every tap
    /// aligns the beat grid so the tap lands on a beat.
    pub fn tap(&mut self, now: f64) {
        self.tempo.tap(now);
        self.grid.on_tap();
        self.clock_grid.on_tap();
    }

    /// Moves the tempo by `delta` BPM and holds it, overriding the
    /// estimator until [`Analyzer::clear_manual_tempo`].
    pub fn nudge_bpm(&mut self, delta: f32) {
        self.tempo.nudge(delta);
    }

    /// Holds the tempo at `bpm`, as an outside clock (MIDI clock) gives it,
    /// until [`Analyzer::clear_manual_tempo`].
    pub fn set_bpm(&mut self, bpm: f32) {
        self.tempo.set_manual(bpm);
        self.clock_grid.set_outside(true);
    }

    /// Holds the tempo at the `bpm` the operator set, until
    /// [`Analyzer::clear_manual_tempo`]. Unlike [`Analyzer::set_bpm`] there
    /// is no clock behind it, so the beat and the bar are still heard in the
    /// music (D1364).
    pub fn hold_bpm(&mut self, bpm: f32) {
        self.tempo.set_manual(bpm);
    }

    /// Whether a tapped tempo is rounded to a whole BPM (D1364).
    pub fn set_round_taps(&mut self, round: bool) {
        self.tempo.set_round_taps(round);
    }

    /// Puts the beat grid at `beat_in_bar` (0 to 4) of the nearest bar: an
    /// outside clock's Start or Song Position (P-20), or the operator saying
    /// "this is beat one" (D1364).
    pub fn sync_beat_in_bar(&mut self, beat_in_bar: f64) {
        self.grid.set_phase(beat_in_bar);
        self.clock_grid.set_phase(beat_in_bar);
        // The grid's beats are numbered anew, and its bars are the clock's.
        self.downbeat.reset();
    }

    /// Says where in the bar (0 to 4) an outside clock is now. The playlist
    /// clock's grid slides onto it; the grid the scenes read is left to the
    /// music (D1155). Nothing while no outside clock sets the tempo.
    pub fn follow_beat_in_bar(&mut self, beat_in_bar: f64) {
        self.clock_grid.follow(beat_in_bar);
    }

    /// Chooses which octave of the tempo to prefer when the music reads as
    /// both, say 87 and 174 BPM (P-25, D1130).
    pub fn set_tempo_reading(&mut self, reading: TempoReading) {
        self.tempo.set_reading(reading);
    }

    /// Hands the tempo back to the automatic estimator.
    pub fn clear_manual_tempo(&mut self) {
        self.tempo.clear_manual();
        if self.clock_grid.bar_is_told() {
            // What was learned meanwhile is not needed: until the music has
            // said otherwise, the bars stay where the clock left them.
            self.downbeat.reset();
        }
        self.clock_grid.set_outside(false);
    }

    /// Whether the operator's tempo (tap or nudge) is in force.
    pub fn manual_tempo(&self) -> bool {
        self.tempo.is_manual()
    }

    /// Processes the samples pushed since the last call and advances
    /// presentation by `dt` seconds. Returns the analyser's own frame.
    ///
    /// Allocation-free; see the module documentation.
    pub fn analyze(&mut self, dt: f32) -> &AudioFrame {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, MAX_DT)
        } else {
            0.0
        };
        self.frame_hops = 0;
        let hops = self.consume_hops();
        if hops == 0 {
            self.starved += dt;
            // Hops already count their own audio time into `quiet_for`; a
            // call that finds no hop only adds its `dt` once the input has
            // really stalled (catching up the stalled time so far), or a
            // fast caller would count the same silence twice.
            if self.starved > STARVE_AFTER {
                let counted = if self.starved - dt > STARVE_AFTER {
                    dt
                } else {
                    self.starved
                };
                self.quiet_for += counted;
                self.mute_for += counted;
            }
        } else {
            self.starved = 0.0;
        }
        if self.starved > STARVE_AFTER {
            // No samples: the waveform is flat, not the last one frozen.
            self.wave.fill(0.0);
        } else {
            self.copy_wave();
        }
        self.advance_outputs(dt);
        self.fill_frame(dt);
        &self.frame
    }

    /// Runs every hop the pushed samples complete; returns how many.
    fn consume_hops(&mut self) -> u32 {
        let backlog_limit = (HISTORY_LEN - FFT_LEN) as u64;
        let backlog = self.written.saturating_sub(self.hop_end);
        if backlog > backlog_limit {
            let skip = (backlog - FFT_LEN as u64) / HOP as u64 * HOP as u64;
            self.hop_end += skip;
        }
        let mut hops = 0;
        while self.hop_end + HOP as u64 <= self.written {
            self.hop_end += HOP as u64;
            self.process_hop();
            hops += 1;
        }
        hops
    }

    /// Copies the newest samples into the waveform buffer.
    fn copy_wave(&mut self) {
        let start = self.written.wrapping_sub(WAVE_LEN as u64);
        for (j, slot) in self.wave.iter_mut().enumerate() {
            let index = (start.wrapping_add(j as u64) as usize) & HISTORY_MASK;
            *slot = self.history.get(index).copied().unwrap_or(0.0);
        }
    }

    /// Transforms the window ending at `hop_end` and updates the trackers.
    fn process_hop(&mut self) {
        let start = self.hop_end.wrapping_sub(FFT_LEN as u64);
        for (j, (slot, w)) in self.fft_in.iter_mut().zip(&self.window).enumerate() {
            let index = (start.wrapping_add(j as u64) as usize) & HISTORY_MASK;
            *slot = self.history.get(index).copied().unwrap_or(0.0) * w;
        }
        let result = self.fft.process_with_scratch(
            &mut self.fft_in,
            &mut self.fft_out,
            &mut self.fft_scratch,
        );
        if result.is_err() {
            return;
        }
        std::mem::swap(&mut self.magnitude, &mut self.previous_magnitude);
        for (m, c) in self.magnitude.iter_mut().zip(&self.fft_out) {
            *m = (c.re * c.re + c.im * c.im).sqrt() * MAG_SCALE;
        }
        blackman_from_hann(&self.fft_out, &mut self.blackman);

        for (bin, level) in self.fine.iter_mut().enumerate() {
            let lo = self.fine_edges.get(bin).copied().unwrap_or(0);
            let hi = self.fine_edges.get(bin + 1).copied().unwrap_or(lo);
            let group = self.magnitude.get(lo..hi).unwrap_or(&[]);
            let power: f32 = group.iter().map(|m| m * m).sum();
            *level = (power / group.len().max(1) as f32).sqrt();
        }
        let reading = self
            .bands
            .measure(&self.magnitude, &self.previous_magnitude);
        let mut rms = [0.0; CHANNELS];
        let mut flux = [0.0; CHANNELS];
        for band in 0..BAND_COUNT {
            let r = reading.rms.get(band).copied().unwrap_or(0.0);
            let f = reading.flux.get(band).copied().unwrap_or(0.0);
            if let (Some(rs), Some(fs)) = (rms.get_mut(band + 1), flux.get_mut(band + 1)) {
                *rs = r;
                *fs = f;
            }
            rms[0] += r * r;
            flux[0] += f;
        }
        rms[0] = rms[0].sqrt();
        (rms[WINDOW], flux[WINDOW]) = BandLayout::measure_range(
            self.window_bins.clone(),
            &self.magnitude,
            &self.previous_magnitude,
        );
        self.pending.energy = [rms[0], rms.get(1).copied().unwrap_or(0.0)];

        // A window still filling is the start of the input, not music.
        if self.hop_end >= FFT_LEN as u64 {
            let highs = reading.rms.iter().skip(Band::MidHigh.index()).copied();
            self.playing = self.room.hear(
                &self.magnitude,
                self.fine.iter().copied().chain(highs),
                rms[0],
                self.hop_dt,
                self.tempo.heard_confidence(),
                if self.microphone {
                    self.response.room
                } else {
                    RoomNoise::Heard
                },
            );
        }

        let rms_decay = decay(self.hop_dt, RMS_PEAK_TAU);
        let song_decay = decay(self.hop_dt, SONG_PEAK_TAU);
        let flux_decay = decay(self.hop_dt, FLUX_PEAK_TAU);
        let average_blend = blend(self.hop_dt, FLUX_AVG_TAU);
        let settling = self.window_settling > 0.0;
        self.window_settling = (self.window_settling - self.hop_dt).max(0.0);
        let forget = decay(self.hop_dt, WINDOW_FORGET);
        let mut hit = [0.0; CHANNELS];
        // What the hits would be, playing or not: a beat in a quiet sound is
        // one sign that something plays.
        let mut heard = [0.0; CHANNELS];
        for c in 0..CHANNELS {
            let (rms_decay, song_decay, flux_decay, song_fall) = if settling && c == WINDOW {
                (forget, forget, forget, WINDOW_FORGET)
            } else {
                (rms_decay, song_decay, flux_decay, SONG_FALL)
            };
            self.rms_peak[c].update(rms[c], rms_decay);
            self.song_peak[c].update(rms[c], song_decay);
            let song = self.song[c].step(
                self.song_peak[c].divisor(),
                self.hop_dt,
                SONG_RISE,
                song_fall,
            );
            let level = if self.playing {
                {
                    let recent = self.rms_peak[c].divisor();
                    let remembered = recent.max(song);
                    rms[c] / (recent + (remembered - recent) * self.response.contrast)
                }
            } else {
                0.0
            };
            self.pending.level[c] = level.clamp(0.0, 1.0);

            self.flux_peak[c].update(flux[c], flux_decay);
            let average = self.flux_average[c];
            let divisor = self.flux_peak[c].divisor();
            let span = (divisor - average).max(0.25 * divisor);
            heard[c] = ((flux[c] - average) / span).clamp(0.0, 1.0);
            hit[c] = if self.playing { heard[c] } else { 0.0 };
            self.pending.hit[c] = self.pending.hit[c].max(hit[c]);
            self.flux_average[c] += (flux[c] - average) * average_blend;
        }

        if self.playing && rms[0] > ACTIVE_RMS {
            self.quiet_for = 0.0;
            self.ever_heard = true;
        } else {
            self.quiet_for += self.hop_dt;
        }
        self.mute_for = if rms[0] > ACTIVE_RMS {
            0.0
        } else {
            self.mute_for + self.hop_dt
        };

        let onset: f32 = ONSET_WEIGHTS
            .iter()
            .enumerate()
            .map(|(band, w)| w * heard.get(band + 1).copied().unwrap_or(0.0))
            .sum();
        self.tempo.observe(onset);

        let gap = if self.tempo.confidence() > 0.3 {
            (0.45 * 60.0 / self.tempo.bpm()).clamp(0.15, 0.4)
        } else {
            0.25
        };
        if self.picker.step(hit[1], self.hop_dt, gap) {
            self.pending.beats += 1;
        }

        // The downbeat estimate hears every hop, not a frame's latest: the
        // hops' alignment to the beat drifts over several beats, and a
        // once-a-frame sample of it reads as an accent on some beats. It
        // takes the raw bass energy (the hits are clamped to 1, so a harder
        // kick would read the same) and the four band levels.
        if self.downbeat_live {
            let ahead = self.frame_hops as f32 * self.hop_dt * self.bpm / 60.0;
            let clock_onset: f32 = CLOCK_ONSET_WEIGHTS
                .iter()
                .enumerate()
                .map(|(band, w)| w * hit.get(band + 1).copied().unwrap_or(0.0))
                .sum();
            self.clock_grid.hear(
                clock_onset,
                f64::from(ahead),
                f64::from(self.hop_dt * self.bpm / 60.0),
                f64::from(CLOCK_LATENCY * self.bpm / 60.0),
            );
            let bands = self.fine;
            self.downbeat
                .observe(self.clock_grid.beats() + f64::from(ahead), rms[1], bands);
        }
        self.frame_hops += 1;
    }

    /// Advances levels, hits, beats, clocks and the beat grid by `dt`.
    fn advance_outputs(&mut self, dt: f32) {
        let starving = self.starved > STARVE_AFTER;
        let active = self.ever_heard && self.quiet_for < SILENCE_HOLD;
        // An operator's tap or an outside clock says there is a beat, and
        // needs no more than some sound (D1227).
        let timed = active || (self.tempo.is_manual() && self.mute_for < SILENCE_HOLD);
        let gain = self.reactivity;

        for c in 0..CHANNELS {
            let level_target = if starving { 0.0 } else { self.pending.level[c] };
            let smoothed =
                self.level[c].step(level_target, dt, self.response.rise, self.response.fall);
            self.hit[c] = self.pending.hit[c].max(self.hit[c] * decay(dt, self.response.hit_fade));
            // The whole spectrum's channel and the window's have no gain of
            // their own.
            let band = c
                .checked_sub(1)
                .and_then(|band| self.response.bands.get(band));
            let gain = gain * band.copied().unwrap_or(1.0);
            self.out_level[c] = (smoothed * gain).clamp(0.0, 1.0);
            self.out_hit[c] = (self.hit[c] * gain).clamp(0.0, 1.0);
            self.presence[c] += (self.out_level[c] - self.presence[c]) * blend(dt, PRESENCE_TAU);
            let rate = self.out_level[c] + HIT_TIME_BOOST * self.out_hit[c];
            self.times[c] += f64::from(dt * self.audio_speed * rate);
        }
        self.pending.hit = [0.0; CHANNELS];
        let whole = self.out_level[0];
        self.curved += f64::from(dt * self.audio_speed * CURVED_TIME_GAIN * whole * whole * whole);

        // Tempo and the beat grid.
        self.gate += (if timed { 1.0 } else { 0.0 } - self.gate) * blend(dt, GATE_TAU);
        if timed {
            self.grid.advance(dt, self.bpm);
            self.clock_grid.advance(dt, self.bpm);
        } else {
            self.grid.unlock();
            self.clock_grid.reset();
            self.downbeat.reset();
            if self.mute_for >= SILENCE_HOLD {
                self.tempo.silence();
            }
        }
        // Only a grid that follows the music says anything about bars; the
        // next frame's hops feed the estimate if this one's does.
        self.downbeat_live = active && self.confidence.value > DOWNBEAT_MIN_TEMPO_CONFIDENCE;
        // A grid that has lost the music (a breakdown) keeps counting, and
        // if the tempo it counted at wandered, its beat numbers no longer
        // mean the beats the estimate was taught on. The estimate is given
        // up on then, and learned again once the grid follows (D1124); a
        // break the tempo rode out keeps it.
        let drifted = self.downbeat_tempo > 0.0
            && (self.bpm - self.downbeat_tempo).abs() > DOWNBEAT_TEMPO_DRIFT * self.downbeat_tempo;
        // The same when the tempo jumps while the grid is live (another
        // track, an octave, a tap): the published tempo glides to it over a
        // second, so this asks how far it has to go and not how far it went
        // since the last call, which depends on how often this is called
        // (D1155).
        let jumped = self.downbeat_live
            && (self.tempo.bpm() - self.bpm).abs() > DOWNBEAT_TEMPO_DRIFT * self.bpm;
        if drifted || jumped {
            self.downbeat.reset();
            self.clock_grid.reset();
        }
        self.downbeat_tempo = if self.downbeat_live {
            self.bpm
        } else if drifted {
            0.0
        } else {
            self.downbeat_tempo
        };
        // What an empty room's noise suggests is nobody's tempo.
        if active || self.tempo.is_manual() {
            self.bpm += (self.tempo.bpm() - self.bpm) * blend(dt, BPM_TAU);
        }
        let confidence_target = if timed { self.tempo.confidence() } else { 0.0 };
        self.confidence
            .step(confidence_target, dt, CONFIDENCE_TAU, CONFIDENCE_TAU);

        // Beats.
        let beats = std::mem::take(&mut self.pending.beats);
        if beats > 0 {
            self.on_beat = 1.0;
            self.beat_count += u64::from(beats);
            if beats % 2 == 1 {
                self.toggled = !self.toggled;
                self.toggle.retarget(if self.toggled { 1.0 } else { 0.0 });
            }
            let value = self.next_random();
            self.random.retarget(value);
            self.grid.on_beat(self.bpm);
        } else {
            self.on_beat *= decay(dt, ONBEAT_TAU);
        }
        self.toggle.advance(dt);
        self.random.advance(dt);

        // Long-form followers.
        self.fade
            .step(if active { 1.0 } else { 0.0 }, dt, FADE_RISE, FADE_FALL);
        let drive = if active {
            (self.out_level[0] + 0.5 * self.out_hit[0]).min(1.0)
        } else {
            0.0
        };
        self.intensity
            .step(drive, dt, INTENSITY_RISE, INTENSITY_FALL);

        self.advance_trail(dt);
    }

    /// Pushes level history at the trail's rate.
    fn advance_trail(&mut self, dt: f32) {
        let interval = self.layout.trail_seconds / self.layout.trail_len as f32;
        self.trail_accrued += dt;
        let due = ((self.trail_accrued / interval) as usize).min(self.trail.len());
        self.trail_accrued = (self.trail_accrued - due as f32 * interval).max(0.0);
        let sample = [
            self.out_level[0],
            self.out_level[1],
            0.5 * (self.out_level[2] + self.out_level[3]),
            self.out_level[4],
        ];
        for _ in 0..due {
            self.trail_head = (self.trail_head + 1) % self.trail.len();
            if let Some(slot) = self.trail.get_mut(self.trail_head) {
                *slot = sample;
            }
        }
    }

    /// The next value in 0..1 from a xorshift32 stream.
    fn next_random(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 / 16_777_216.0
    }

    /// Writes scalars, trail and spectrum textures into the frame.
    fn fill_frame(&mut self, dt: f32) {
        let beats = self.grid.beats();
        let twitch = {
            let whole = beats.floor();
            let part = (beats - whole) as f32;
            let jump = (1.0 - (-TWITCH_SHARPNESS * part).exp()) / (1.0 - (-TWITCH_SHARPNESS).exp());
            (whole + f64::from(jump)) as f32
        };
        let phase = |period: f32| ((beats / f64::from(period)).fract()) as f32;
        let channel = |values: &[f32; CHANNELS], c: usize| values.get(c).copied().unwrap_or(0.0);

        self.frame.sample_rate = self.sample_rate;
        self.frame.inputs = self.inputs;
        self.frame.energy = if self.starved > STARVE_AFTER {
            [0.0; 2]
        } else {
            self.pending.energy
        };
        self.frame.window = [self.out_level[WINDOW], self.out_hit[WINDOW]];
        self.frame.playing = self.ever_heard && self.quiet_for < SILENCE_HOLD;
        self.frame.grid_beats = self.clock_grid.published();
        // An outside clock that has named its bar is not guessed against: its
        // bars start on the grid's multiples of four (D1155).
        self.frame.downbeat = if self.clock_grid.bar_is_told() {
            [0.0, 1.0]
        } else {
            self.downbeat
                .estimate()
                .map_or([0.0; 2], |bar| [f32::from(bar.offset), bar.confidence])
        };
        self.frame.pulse = Pulse::new(
            self.bpm,
            self.confidence.value,
            self.frame.grid_beats,
            self.frame.downbeat,
        );
        for (slot, signal) in self.frame.scalars.iter_mut().zip(&self.signals) {
            *slot = match *signal {
                Signal::Level(c) => channel(&self.out_level, c),
                Signal::Hits(c) => channel(&self.out_hit, c),
                Signal::Time(c) => self.times.get(c).copied().unwrap_or(0.0) as f32,
                Signal::CurvedTime => self.curved as f32,
                Signal::Presence(c) => channel(&self.presence, c),
                Signal::OnBeat => self.on_beat,
                Signal::ToggleOnBeat => self.toggle.value(),
                Signal::RandomOnBeat => self.random.value(),
                Signal::BeatTime => self.beat_count as f32,
                Signal::Bpm => self.bpm,
                Signal::BpmConfidence => self.confidence.value,
                Signal::BpmTwitcher => twitch,
                Signal::BpmSin(period) => self.gate * (0.5 + 0.5 * (TAU * phase(period)).sin()),
                Signal::BpmTri(period) => self.gate * (1.0 - (2.0 * phase(period) - 1.0).abs()),
                Signal::FadeInOut => self.fade.value,
                Signal::Intensity => self.intensity.value,
                Signal::Constant(value) => value,
            };
        }

        let len = self.trail.len();
        for (i, texel) in self.frame.level_trail.iter_mut().enumerate() {
            let index = (self.trail_head + len - i.min(len - 1)) % len;
            *texel = self.trail.get(index).copied().unwrap_or([0.0; 4]);
        }

        // A stalled input draws silence, as the levels already fall to it;
        // the hop's own magnitudes stay put for the next hop's flux.
        let (magnitude, blackman) = if self.starved > STARVE_AFTER {
            (&self.silent_magnitude, &self.silent_magnitude)
        } else {
            (&self.magnitude, &self.blackman)
        };
        self.spectra
            .update(magnitude, blackman, &self.wave, dt, &mut self.frame);
    }
}

/// The Blackman-windowed magnitudes of a block from its Hann-windowed
/// spectrum `hann`, into `out` on [`BLACKMAN_SCALE`].
///
/// Both windows are periodic sums of cosines, so the browser's Blackman
/// (0.42, 0.5, 0.08) is Hann times `0.68 - 0.32 cos`, which in frequency is a
/// three-tap kernel on the complex bins: `0.68 H[k] - 0.16 (H[k-1] + H[k+1])`.
/// That is exact, and costs a pass over the bins instead of a second
/// transform. Past either end the spectrum of a real block mirrors as its
/// conjugate. No allocation.
fn blackman_from_hann(hann: &[Complex<f32>], out: &mut [f32]) {
    let n = hann.len();
    let at = |k: isize| -> Complex<f32> {
        let mirrored = if k < 0 {
            k.unsigned_abs()
        } else if k as usize >= n {
            (2 * (n - 1)).saturating_sub(k as usize)
        } else {
            k as usize
        };
        let value = hann.get(mirrored).copied().unwrap_or_default();
        if k < 0 || k as usize >= n {
            value.conj()
        } else {
            value
        }
    };
    for (k, slot) in out.iter_mut().enumerate().take(n) {
        let k = k as isize;
        let b = at(k) * 0.68 - (at(k - 1) + at(k + 1)) * 0.16;
        *slot = b.norm() * BLACKMAN_SCALE;
    }
}

impl std::fmt::Debug for Analyzer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Analyzer")
            .field("sample_rate", &self.sample_rate)
            .field("layout", &self.layout)
            .field("bpm", &self.bpm)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The magnitudes of `block` under a periodic window `w`, on `scale`.
    fn windowed(block: &[f32], w: impl Fn(f32) -> f32, scale: f32) -> anyhow::Result<Vec<f32>> {
        let n = block.len();
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n);
        let mut input: Vec<f32> = (0..n)
            .map(|i| block.get(i).copied().unwrap_or(0.0) * w(TAU * i as f32 / n as f32))
            .collect();
        let mut output = fft.make_output_vec();
        fft.process(&mut input, &mut output)
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        Ok(output.iter().map(|c| c.norm() * scale).collect())
    }

    #[test]
    fn the_blackman_slice_from_the_hann_spectrum_is_a_blackman_transform() -> anyhow::Result<()> {
        // Two tones and a little noise-like ripple, with energy at both ends.
        let block: Vec<f32> = (0..FFT_LEN)
            .map(|i| {
                let t = i as f32;
                0.6 * (t * 0.031).sin()
                    + 0.3 * (t * 1.7).cos()
                    + 0.05 * ((t * t) * 0.001).sin()
                    + 0.1
            })
            .collect();
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT_LEN);
        let mut input: Vec<f32> = block
            .iter()
            .enumerate()
            .map(|(i, x)| x * (0.5 - 0.5 * (TAU * i as f32 / FFT_LEN as f32).cos()))
            .collect();
        let mut hann = fft.make_output_vec();
        fft.process(&mut input, &mut hann)
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let mut derived = vec![0.0; hann.len()];
        blackman_from_hann(&hann, &mut derived);

        let direct = windowed(
            &block,
            |a| 0.42 - 0.5 * a.cos() + 0.08 * (2.0 * a).cos(),
            BLACKMAN_SCALE,
        )?;
        let worst = derived
            .iter()
            .zip(&direct)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            worst < 1e-3,
            "the three-tap kernel matches a direct Blackman transform: off by {worst}"
        );
        Ok(())
    }

    #[test]
    fn a_sine_peaks_at_the_same_level_under_either_window() -> anyhow::Result<()> {
        // A sine centred on bin 100, at full scale.
        let block: Vec<f32> = (0..FFT_LEN)
            .map(|i| (TAU * 100.0 * i as f32 / FFT_LEN as f32).sin())
            .collect();
        let hann = windowed(&block, |a| 0.5 - 0.5 * a.cos(), MAG_SCALE)?;
        let blackman = windowed(
            &block,
            |a| 0.42 - 0.5 * a.cos() + 0.08 * (2.0 * a).cos(),
            BLACKMAN_SCALE,
        )?;
        let (h, b) = (
            hann.get(100).copied().unwrap_or(0.0),
            blackman.get(100).copied().unwrap_or(0.0),
        );
        assert!(
            (h - 1.0).abs() < 1e-3 && (b - 1.0).abs() < 1e-3,
            "both read 1.0 at the peak: hann {h}, blackman {b}"
        );
        Ok(())
    }
}

/// Where each of the fine profile's groups starts in the FFT, for a sample
/// rate: log-spaced from [`FINE_LOW_HZ`] to [`FINE_HIGH_HZ`], each at least
/// one bin wide.
fn fine_edges(rate: f32) -> [usize; BANDS + 1] {
    let bin_hz = rate / FFT_LEN as f32;
    let mut edges = [0_usize; BANDS + 1];
    let mut previous = 0_usize;
    for (i, edge) in edges.iter_mut().enumerate() {
        let hz = FINE_LOW_HZ * (FINE_HIGH_HZ / FINE_LOW_HZ).powf(i as f32 / BANDS as f32);
        let bin = ((hz / bin_hz).round() as usize).max(previous + usize::from(i > 0));
        *edge = bin.min(FFT_LEN / 2);
        previous = *edge;
    }
    edges
}

#[cfg(test)]
mod fine_edge_tests {
    use super::*;
    use anyhow::{Result, ensure};

    #[test]
    fn the_fine_groups_are_ordered_non_empty_and_inside_the_fft() -> Result<()> {
        for rate in [8_000.0_f32, 44_100.0, 48_000.0, 96_000.0, 192_000.0] {
            let edges = fine_edges(rate);
            for pair in edges.windows(2) {
                let [lo, hi] = pair else { continue };
                ensure!(hi > lo, "{rate} Hz: a group of {lo}..{hi} is empty");
            }
            let last = edges.last().copied().unwrap_or(0);
            ensure!(
                last <= FFT_LEN / 2,
                "{rate} Hz: ends at {last}, past the FFT"
            );
        }
        Ok(())
    }
}

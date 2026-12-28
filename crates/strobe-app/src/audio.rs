// ============================================================================
// Module:       strobe_app::audio
// Description:  The app's audio input: live capture from strobe-audio when a
//               device exists, the synthetic track when it does not, and the
//               settings the UI changes (device, reactivity, speed, tap).
//
// Dependencies: strobe-audio (Capture, AudioFrame); strobe-scene (synthetic);
//               strobe-diag (failures); crate::ui::model (AudioPanel)
// ============================================================================

//! Audio input.
//!
//! One [`AudioInput`] lives for the whole run, not per scene: switching
//! scenes must not restart capture or lose a tapped tempo.
//!
//! ## Which source is active
//!
//! ```text
//! start ── background thread ──▶ Capture::start_resilient (may take seconds)
//!            │                          │
//!      silent until it arrives          ▼
//!                      Running ────────▶ live    (frames from the analyser)
//!                      SilentFallback ─▶ silent  (nothing moves by itself, D1227)
//!                      Recovering ─────▶ keep whichever was active
//! ```
//!
//! Each change is logged once, and shown in the status bar. A device that
//! is lost *after* having worked is reported as a structured `AUDIO`
//! failure; a machine that simply has no device logs a single warning,
//! because that is not a fault. `strobe-audio` keeps retrying in the
//! background, so a device plugged in later takes over by itself.
//!
//! ## Never blocking the render thread
//!
//! Everything that can wait runs on its own thread: opening the device
//! (WASAPI can take seconds) and enumerating devices. The render thread
//! polls both with `try_recv`. Per frame it does one atomic state read and
//! one wait-free snapshot copy into a buffer that is reused; the capture's
//! `status()` takes a lock and is read at most twice a second, from the
//! control window's path.
//!
//! ## The synthetic track
//!
//! Only `--audio synthetic` and `--audio ambient` play it. It also fills `syn_Spectrum` and `syn_LevelTrail`
//! ([`strobe_scene::synthetic::fill_textures`]), so a scene that draws the
//! spectrum has one to draw.

use crate::ui::model::AudioPanel;
use std::ops::RangeInclusive;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};
use strobe_audio::bands::{BAND_COUNT, Band};
use strobe_audio::capture::{
    Capture, CaptureConfig, CaptureError, CaptureState, CaptureStatus, ChannelPick, DeviceChoice,
    DeviceInfo, list_devices,
};
use strobe_audio::response::{Response, Sensitivity};
use strobe_audio::window::Window;
use strobe_audio::{AudioFrame, BPM_DEFAULT, BPM_MAX, BPM_MIN, Layout, TempoReading};
use strobe_diag::failure::{self, Failure, Subsystem};
use strobe_scene::audio::SCALARS;

/// The range of the reactivity and audio-speed gains (the analyser clamps
/// to the same range).
pub const GAIN: RangeInclusive<f32> = 0.0..=4.0;

/// `gain` in [`GAIN`]; neutral when it is no number, as a file can say.
fn in_gain(gain: f32) -> f32 {
    if gain.is_finite() {
        gain.clamp(*GAIN.start(), *GAIN.end())
    } else {
        1.0
    }
}

/// `bpm` in the range a beat clock runs at; the default when it is no
/// number, as a file can say.
fn in_tempo(bpm: f32) -> f32 {
    if bpm.is_finite() {
        bpm.clamp(BPM_MIN, BPM_MAX)
    } else {
        BPM_DEFAULT
    }
}

/// How often the capture's status (which takes a lock) is re-read.
const STATUS_PERIOD: Duration = Duration::from_millis(500);

/// Where the frames in use come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The fixed 120 BPM pattern, when it was asked for
    /// (`--audio synthetic`, `--audio ambient`).
    Synthetic,
    /// No input is open: silence, never a made-up beat (D1227).
    Silent,
    /// A capture device through the analyser.
    Live,
}

/// The status line when capture could not start at all.
const NO_INPUT: &str = "no input could be opened";

/// The longest the audio can be delayed against the picture, in seconds
/// (P-22).
pub const MAX_DELAY: f32 = 0.5;

/// Frames kept for a delay: half a second at 144 Hz, with room.
const HISTORY: usize = 96;

/// Where the beat's tempo comes from (P-20, D1364).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TempoSource {
    /// Heard in the music.
    #[default]
    Auto,
    /// Tapped, and held until another is chosen. Until the second tap the
    /// tempo stays what it was.
    Tap,
    /// The number the operator set.
    Manual,
    /// The tempo of a MIDI clock, when a device sends one.
    MidiClock,
}

impl TempoSource {
    /// Every source, in the order the switch shows them.
    pub const ALL: [Self; 4] = [Self::Auto, Self::Tap, Self::Manual, Self::MidiClock];

    /// The name saved in the settings. `audio` is what Auto was called when
    /// a tap was part of it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "audio",
            Self::Tap => "tap",
            Self::Manual => "manual",
            Self::MidiClock => "midi-clock",
        }
    }

    /// The inverse of [`Self::key`].
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|source| source.key() == key)
    }

    /// What Settings calls it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Tap => "Tap",
            Self::Manual => "Manual",
            Self::MidiClock => "MIDI",
        }
    }
}

/// A step the operator takes with the tempo (D1364): a button beside the
/// BPM, a key, a pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempoStep {
    /// Follow the music again.
    Auto,
    /// One BPM slower, and hold it.
    Slower,
    /// One BPM faster, and hold it.
    Faster,
    /// Half the tempo, and hold it.
    Halve,
    /// Twice the tempo, and hold it.
    Double,
    /// This moment is beat one of the bar.
    BeatOne,
}

impl TempoStep {
    /// The tempo this step makes of `bpm`: `None` for a step that sets
    /// none, or one that would leave the range the beat clock can run at.
    /// A step of one lands on whole numbers, so 127.6 goes up to 128.
    pub fn from(self, bpm: f32) -> Option<f32> {
        let stepped = match self {
            Self::Auto | Self::BeatOne => return None,
            Self::Slower => bpm.ceil() - 1.0,
            Self::Faster => bpm.floor() + 1.0,
            Self::Halve => bpm / 2.0,
            Self::Double => bpm * 2.0,
        };
        (BPM_MIN..=BPM_MAX).contains(&stepped).then_some(stepped)
    }
}

/// How a device's settings are filed: by its id, or by which default it is.
pub fn choice_key(choice: &DeviceChoice) -> String {
    match choice {
        DeviceChoice::DefaultInput => "default-input".to_string(),
        DeviceChoice::DefaultLoopback => "default-loopback".to_string(),
        DeviceChoice::ById(id) => format!("id:{id}"),
    }
}

/// What a start opens when nothing was chosen (D1340): on Windows what the
/// computer plays, and otherwise the default input. Linux can capture what it
/// plays too, but not every sound server does it and no real machine has been
/// seen to yet (D1363, backlog R-08).
pub const FIRST_CHOICE: DeviceChoice = if cfg!(windows) {
    DeviceChoice::DefaultLoopback
} else {
    DeviceChoice::DefaultInput
};

/// The device a saved [`choice_key`] names; `None` for a key that is not one.
pub fn choice_from_key(key: &str) -> Option<DeviceChoice> {
    match key {
        "default-input" => Some(DeviceChoice::DefaultInput),
        "default-loopback" => Some(DeviceChoice::DefaultLoopback),
        other => other
            .strip_prefix("id:")
            .filter(|id| !id.is_empty())
            .map(|id| DeviceChoice::ById(id.to_string())),
    }
}

/// Notices that capture stopped working, once per failure (P-18): the
/// device went away or its stream broke, so the list of devices is read
/// again for the operator to pick another.
#[derive(Debug, Default)]
pub struct FailWatch {
    failing: bool,
}

impl FailWatch {
    /// Takes the capture's state this frame; true on the frame it turns
    /// from working to not working. `None` (no capture yet) changes
    /// nothing.
    pub fn note(&mut self, state: Option<CaptureState>) -> bool {
        let Some(state) = state else {
            return false;
        };
        let failing = state != CaptureState::Running;
        let started = failing && !self.failing;
        self.failing = failing;
        started
    }
}

/// The result of opening capture on its own thread.
type Started = Result<Capture, CaptureError>;

/// The result of listing devices on its own thread.
type Listed = Result<Vec<DeviceInfo>, String>;

/// The audio clocks that carry on across a change of source (D701, P-09),
/// and whether each counts beats, whose offset is kept whole.
const CLOCKS: [(&str, bool); 8] = [
    ("syn_Time", false),
    ("syn_BassTime", false),
    ("syn_MidTime", false),
    ("syn_MidHighTime", false),
    ("syn_HighTime", false),
    ("syn_CurvedTime", false),
    ("syn_BeatTime", true),
    ("syn_BPMTwitcher", true),
];

/// Where `syn_BeatTime` and `syn_BPMTwitcher` sit in [`CLOCKS`]: the second
/// carries the beat grid across a change of source, and with it the frame's
/// `grid_beats` the playlist clock counts bars on (D1128).
const BEAT_CLOCK: usize = 6;
const GRID_CLOCK: usize = 7;

/// The app's audio input and its settings.
pub struct AudioInput {
    /// Whether capture was asked for at all (`--audio synthetic` says no).
    wants_capture: bool,
    capture: Option<Capture>,
    /// The running capture's tap for NDI's sound (D1100), kept so it can be
    /// lent without an `Arc` clone a frame.
    tap: Option<strobe_audio::capture::AudioTap>,
    starting: Option<Receiver<Started>>,
    devices: Vec<DeviceInfo>,
    listing: Option<Receiver<Listed>>,
    choice: DeviceChoice,
    /// The device the capture being opened was started with; a different
    /// `choice` made meanwhile is passed on when it arrives.
    opening: DeviceChoice,
    reactivity: f32,
    speed: f32,
    /// The meta controls' reactivity and audio speed (D184). The effective
    /// gain is the panel's times this.
    meta_gain: [f32; 2],
    /// The effective gains last sent to the capture, so it is told on change.
    pushed_gain: [f32; 2],
    /// Notices capture failing, to read the device list again (P-18).
    fail_watch: FailWatch,
    /// The channels of the device that are read (P-22).
    channels: ChannelPick,
    /// Where the tempo comes from (P-20).
    tempo_source: TempoSource,
    /// The tempo held while the source is [`TempoSource::Manual`] (D1364).
    manual_bpm: f32,
    /// Whether a tapped tempo is rounded to a whole BPM (D1364).
    round_taps: bool,
    /// Which octave of the tempo to prefer (P-25).
    tempo_reading: TempoReading,
    /// The tempo a MIDI clock gave last, for the panel.
    midi_bpm: Option<f32>,
    /// Seconds the audio is delayed against the picture (P-22).
    delay: f32,
    /// Frames of the last [`MAX_DELAY`] seconds, as `(run time, frame)`,
    /// allocated when a delay is set and written in a ring.
    history: Vec<(f64, AudioFrame)>,
    history_next: usize,
    /// The frame handed to the renderer; its vectors are sized once.
    frame: AudioFrame,
    /// Seconds of the run, advanced once a frame ([`Self::advance`]): the
    /// synthetic track is evaluated here, not at each caller's scene time,
    /// so every scene on synthetic audio hears the same moment (D701).
    run_time: f64,
    /// Where each clock in [`CLOCKS`] sits in the scalars.
    clock_slots: [Option<usize>; CLOCKS.len()],
    /// Added to each clock so it carries on across a change of source
    /// (D701, P-09): taken at the switch, kept for the rest of the run.
    clock_offsets: [f32; CLOCKS.len()],
    /// Each clock as last shown, offset included.
    clock_shown: [f32; CLOCKS.len()],
    /// Which source the last frame came from.
    produced: Option<Source>,
    trail_seconds: f32,
    bpm_index: Option<usize>,
    source: Source,
    /// The last source that was logged, so each change is said once.
    announced: Option<Source>,
    /// Whether a device has ever delivered audio in this run.
    was_live: bool,
    /// The device that was last live: a capture that lost its device has
    /// already forgotten the name when the loss is reported (D1201).
    live_device: Option<String>,
    /// The drops, breakdowns and new songs of the run, for the controls
    /// that react to them (D1220).
    ear: crate::react::Ear,
    /// How levels and hits answer (D1230).
    response: Response,
    /// The operator's frequency window (D1330).
    window: Window,
    /// Where each band's level and hits are in the scalars, bass first: what
    /// the window reads on the synthetic track ([`Self::synthetic_window`]).
    band_slots: [[Option<usize>; 2]; BAND_COUNT],
    /// How readily a drop or a breakdown is called, and a new song.
    drop_sensitivity: Sensitivity,
    song_sensitivity: Sensitivity,
    /// Taps of the tempo so far, for the song watch ([`Self::taps`]).
    taps: u32,
    status: CaptureStatus,
    status_read: Option<Instant>,
    label: String,
    /// `--audio ambient`: the synthetic track made calm, if asked for.
    ambient: Option<Ambient>,
    /// This run only controls another Strobe (`--control`), so a machine
    /// with no input device is not worth a warning.
    controller: bool,
}

/// The synthetic track without a beat (`--audio ambient`): hits and beat
/// triggers held at zero, levels a slow swell, the textures damped. The
/// clocks keep running so scenes still move, but without the beat: the
/// synthetic track's clocks are smooth integrals (D330), yet their rates
/// still follow the kick, and a clock that surges on the beat is a beat.
/// Here each band clock is the exact integral of its band's swell and
/// `syn_CurvedTime` runs at a steady rate (D329). `syn_BeatTime`, which
/// counts beats evenly, and the smooth tempo shapes are the synthetic
/// track's. Indices are resolved once; per frame it only writes into the
/// frame.
#[derive(Debug)]
struct Ambient {
    /// Scalars held at zero: hits, beat triggers, the twitcher.
    zero: Vec<usize>,
    /// Level scalars, replaced by the swell.
    levels: Vec<usize>,
    /// Band clocks, each with the band whose swell drives it.
    clocks: Vec<(usize, usize)>,
    /// `syn_CurvedTime`.
    curved: Option<usize>,
}

impl Ambient {
    /// How much of the synthetic textures' amplitude is kept.
    const TEXTURE_GAIN: f32 = 0.35;
    /// The swell's period in seconds.
    const SWELL_PERIOD: f64 = 16.0;
    /// The swell's centre and depth.
    const SWELL: (f64, f64) = (0.35, 0.1);
    /// How far each band's swell is out of step with the previous band's,
    /// in radians.
    const BAND_SHIFT: f64 = 0.7;
    /// A band clock runs at this plus its band's level, as the synthetic
    /// track's do.
    const CLOCK_BASE: f64 = 0.6;

    fn new() -> Self {
        const ZERO: &[&str] = &[
            "syn_Hits",
            "syn_BassHits",
            "syn_MidHits",
            "syn_MidHighHits",
            "syn_HighHits",
            "syn_OnBeat",
            "syn_ToggleOnBeat",
            "syn_RandomOnBeat",
            "syn_BPMTwitcher",
        ];
        const LEVELS: &[&str] = &[
            "syn_Level",
            "syn_BassLevel",
            "syn_MidLevel",
            "syn_MidHighLevel",
            "syn_HighLevel",
        ];
        const CLOCKS: &[&str] = &[
            "syn_Time",
            "syn_BassTime",
            "syn_MidTime",
            "syn_MidHighTime",
            "syn_HighTime",
        ];
        let index = |name: &str| SCALARS.iter().position(|scalar| *scalar == name);
        let find = |names: &[&str]| names.iter().filter_map(|name| index(name)).collect();
        Self {
            zero: find(ZERO),
            levels: find(LEVELS),
            clocks: CLOCKS
                .iter()
                .enumerate()
                .filter_map(|(band, name)| Some((index(name)?, band)))
                .collect(),
            curved: index("syn_CurvedTime"),
        }
    }

    /// The swell of `band` at `time`: each band a little out of step with
    /// the others.
    fn swell(time: f64, band: usize) -> f64 {
        let omega = std::f64::consts::TAU / Self::SWELL_PERIOD;
        Self::SWELL.0 + Self::SWELL.1 * (omega * time + band as f64 * Self::BAND_SHIFT).sin()
    }

    /// The clock of `band` at `time`: the integral from 0 of
    /// `CLOCK_BASE + swell(band)`, so it never steps and never runs back.
    fn clock(time: f64, band: usize) -> f64 {
        let omega = std::f64::consts::TAU / Self::SWELL_PERIOD;
        let shift = band as f64 * Self::BAND_SHIFT;
        (Self::CLOCK_BASE + Self::SWELL.0) * time
            + Self::SWELL.1 / omega * (shift.cos() - (omega * time + shift).cos())
    }

    /// Calms a frame the synthetic track just filled for scene time `time`.
    fn calm(&self, time: f32, frame: &mut AudioFrame) {
        let time = f64::from(time);
        let mut set = |index: usize, value: f64| {
            if let Some(slot) = frame.scalars.get_mut(index) {
                *slot = value as f32;
            }
        };
        for &index in &self.zero {
            set(index, 0.0);
        }
        for (band, &index) in self.levels.iter().enumerate() {
            set(index, Self::swell(time, band));
        }
        for &(index, band) in &self.clocks {
            set(index, Self::clock(time, band));
        }
        if let Some(index) = self.curved {
            // The synthetic track's curved rate at the swell's centre.
            set(index, (0.5 + 1.5 * Self::SWELL.0 * Self::SWELL.0) * time);
        }
        for texel in frame
            .spectrum
            .iter_mut()
            .chain(frame.level_trail.iter_mut())
        {
            for channel in texel.iter_mut() {
                *channel *= Self::TEXTURE_GAIN;
            }
        }
    }
}

impl std::fmt::Debug for AudioInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioInput")
            .field("source", &self.source)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

impl AudioInput {
    /// Audio for a new run. With `capture` true, opening [`FIRST_CHOICE`]
    /// and listing devices start on background threads; the frames are
    /// silent until a device is open.
    pub fn new(capture: bool) -> Self {
        let layout = Layout::default();
        let mut input = Self {
            wants_capture: capture,
            capture: None,
            tap: None,
            starting: None,
            devices: Vec::new(),
            listing: None,
            choice: FIRST_CHOICE,
            opening: FIRST_CHOICE,
            reactivity: 1.0,
            speed: 1.0,
            meta_gain: [1.0, 1.0],
            ear: crate::react::Ear::default(),
            response: Response::default(),
            window: Window::default(),
            band_slots: [
                ["syn_BassLevel", "syn_BassHits"],
                ["syn_MidLevel", "syn_MidHits"],
                ["syn_MidHighLevel", "syn_MidHighHits"],
                ["syn_HighLevel", "syn_HighHits"],
            ]
            .map(|names| names.map(|name| SCALARS.iter().position(|n| *n == name))),
            drop_sensitivity: Sensitivity::default(),
            song_sensitivity: Sensitivity::default(),
            pushed_gain: [1.0, 1.0],
            fail_watch: FailWatch::default(),
            channels: ChannelPick::All,
            tempo_source: TempoSource::Auto,
            manual_bpm: BPM_DEFAULT,
            round_taps: false,
            tempo_reading: TempoReading::Auto,
            midi_bpm: None,
            delay: 0.0,
            history: Vec::new(),
            history_next: 0,
            frame: AudioFrame::silent(layout),
            run_time: 0.0,
            clock_slots: CLOCKS.map(|(name, _)| SCALARS.iter().position(|n| *n == name)),
            clock_offsets: [0.0; CLOCKS.len()],
            clock_shown: [0.0; CLOCKS.len()],
            produced: None,
            trail_seconds: layout.trail_seconds,
            bpm_index: SCALARS.iter().position(|name| *name == "syn_BPM"),
            source: if capture {
                Source::Silent
            } else {
                Source::Synthetic
            },
            announced: None,
            was_live: false,
            live_device: None,
            taps: 0,
            status: CaptureStatus::default(),
            status_read: None,
            label: String::new(),
            ambient: None,
            controller: false,
        };
        if capture {
            input.label = "opening the audio input...".to_string();
            input.start_capture();
            input.refresh_devices();
        } else {
            input.label = "synthetic (forced)".to_string();
            input.announced = Some(Source::Synthetic);
        }
        input
    }

    /// With `ambient` true, the synthetic track plays without its beat
    /// (`--audio ambient`). Only meaningful without capture.
    ///
    /// This is where a forced source is logged, once, because only here is
    /// the choice final: `--audio ambient` and `--audio synthetic` both
    /// start from `new(false)`.
    pub fn with_ambient(mut self, ambient: bool) -> Self {
        if ambient {
            self.ambient = Some(Ambient::new());
            self.label = "ambient (no beat)".to_string();
            log::info!("ambient source (--audio ambient): synthetic without hits or beats");
        } else if !self.wants_capture {
            log::info!("synthetic source (--audio synthetic)");
        }
        self
    }

    /// Marks a run that only controls another Strobe (`--control`): it may
    /// have no audio input, and says so at info level, not as a warning.
    pub fn with_controller(mut self, controller: bool) -> Self {
        self.controller = controller;
        self
    }

    /// The level at which "no usable capture device" is logged.
    fn no_device_level(&self) -> log::Level {
        if self.controller {
            log::Level::Info
        } else {
            log::Level::Warn
        }
    }

    fn start_capture(&mut self) {
        self.opening = self.choice.clone();
        let config = CaptureConfig {
            device: self.choice.clone(),
            layout: Layout::default(),
        };
        let (sender, receiver) = channel();
        let spawned = std::thread::Builder::new()
            .name("strobe-audio-open".to_string())
            .spawn(move || {
                // The UI stopped waiting for this open (it was replaced or
                // the app is closing); the capture is dropped with the
                // message.
                let _ = sender.send(Capture::start_resilient(config));
            });
        match spawned {
            Ok(_) => self.starting = Some(receiver),
            Err(error) => {
                self.label = NO_INPUT.to_string();
                failure::report(
                    Failure::new(Subsystem::Audio, "start")
                        .message(error)
                        .action("no sound is heard; choose an input in Settings to try again"),
                );
            }
        }
    }

    /// Re-reads the list of capturable devices on a background thread.
    pub fn refresh_devices(&mut self) {
        if self.listing.is_some() {
            return;
        }
        let (sender, receiver) = channel();
        let spawned = std::thread::Builder::new()
            .name("strobe-audio-list".to_string())
            .spawn(move || {
                // The UI stopped waiting for this listing; a newer one is on
                // its way.
                let _ = sender.send(list_devices().map_err(|e| e.to_string()));
            });
        if spawned.is_ok() {
            self.listing = Some(receiver);
        }
    }

    /// Collects whatever the background threads have finished. Only
    /// `try_recv`: never waits.
    fn poll_threads(&mut self) {
        if let Some(receiver) = &self.starting {
            match receiver.try_recv() {
                Ok(Ok(capture)) => {
                    let gains = self.effective_gains();
                    capture.set_reactivity(gains[0]);
                    capture.set_audio_speed(gains[1]);
                    self.pushed_gain = gains;
                    capture.set_channels(self.channels);
                    capture.set_response(self.response);
                    capture.set_window(self.window);
                    // Saved settings are applied at launch while the device
                    // is still opening on its thread: a capture that did not
                    // exist then is given them here (P-25).
                    capture.set_tempo_reading(self.tempo_reading);
                    capture.set_round_taps(self.round_taps);
                    capture.set_held_bpm(self.held_bpm());
                    capture.set_external_bpm(
                        self.midi_bpm
                            .filter(|_| self.tempo_source == TempoSource::MidiClock),
                    );
                    if self.choice != self.opening {
                        // Chosen in Settings while this capture was opening.
                        capture.select_device(self.choice.clone());
                    }
                    self.tap = Some(capture.audio_tap());
                    self.capture = Some(capture);
                    self.starting = None;
                }
                Ok(Err(error)) => {
                    self.starting = None;
                    self.label = NO_INPUT.to_string();
                    failure::report(
                        Failure::new(Subsystem::Audio, "start")
                            .message(error)
                            .action("no sound is heard; choose an input in Settings to try again"),
                    );
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.starting = None;
                    self.label = NO_INPUT.to_string();
                }
            }
        }
        if let Some(receiver) = &self.listing {
            match receiver.try_recv() {
                Ok(Ok(devices)) => {
                    log::info!("audio: {}", crate::diagnose::audio_devices_line(&devices));
                    self.devices = devices;
                    self.listing = None;
                }
                Ok(Err(error)) => {
                    log::warn!("could not list devices: {error}");
                    self.listing = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.listing = None,
            }
        }
    }

    /// Advances the run clock the synthetic track is read at, once a frame,
    /// by the time the app counts as heard (D300, D701).
    pub fn advance(&mut self, dt: f32) {
        if dt.is_finite() && dt > 0.0 {
            self.run_time += f64::from(dt);
        }
    }

    /// The audio for this frame. `_time` is the caller's scene time, kept
    /// for the callers' sake: live frames are the analyser's latest
    /// snapshot, and the synthetic track is read at the run clock
    /// ([`Self::advance`]), so a scene that restarts at a cue does not
    /// restart its audio (D701). Across a change of source every clock in
    /// [`CLOCKS`] carries on from where it was shown. No allocation and no
    /// waiting after the first call.
    pub fn frame_at(&mut self, _time: f32) -> &AudioFrame {
        self.build_frame();
        self.apply_delay();
        &self.frame
    }

    /// Fills `self.frame` with this frame's audio, from the capture or the
    /// synthetic track.
    fn build_frame(&mut self) {
        let time = self.run_time as f32;
        self.poll_threads();
        let state = self.capture.as_ref().map(Capture::state);
        let desired = match state {
            Some(CaptureState::Running) => Some(Source::Live),
            Some(CaptureState::SilentFallback) => Some(Source::Silent),
            Some(CaptureState::Recovering) | None => None,
        };
        if let Some(desired) = desired {
            self.source = desired;
            if self.announced != Some(desired) {
                self.announce(desired);
            }
        }
        self.refresh_on_failure(state);
        match (self.source, self.capture.as_ref()) {
            (Source::Live, Some(capture)) => {
                capture.snapshot_into(&mut self.frame);
                self.carry_clocks(Source::Live);
                self.carry_grid();
            }
            (Source::Live | Source::Silent, _) => {
                self.frame.quiet();
                self.carry_clocks(Source::Silent);
                self.carry_grid();
            }
            (Source::Synthetic, _) => {
                strobe_scene::synthetic::fill(time, &mut self.frame.scalars);
                self.frame.playing = true;
                // Its grid is the beat counter: one a beat, evenly (D330).
                self.frame.grid_beats = self
                    .clock_slots
                    .get(BEAT_CLOCK)
                    .copied()
                    .flatten()
                    .and_then(|slot| self.frame.scalars.get(slot))
                    .map_or(0.0, |beats| f64::from(*beats));
                // The synthetic track has no song structure (D226).
                self.frame.energy = [0.0; 2];
                self.frame.downbeat = [0.0; 2];
                // No analyser: an import's iSampleRate falls back (I-09).
                self.frame.sample_rate = 0.0;
                strobe_scene::synthetic::fill_textures(
                    time,
                    &mut self.frame.spectrum,
                    &mut self.frame.level_trail,
                    self.trail_seconds,
                );
                // The browser-matched Shadertoy bytes come from the
                // analyser alone; empty, the player resamples them from
                // the synthetic spectrum above.
                self.frame.shadertoy.clear();
                if let Some(ambient) = &self.ambient {
                    ambient.calm(time, &mut self.frame);
                }
                self.frame.window = self.synthetic_window();
                self.carry_clocks(Source::Synthetic);
                self.carry_grid();
            }
        }
    }

    /// The frequency window on the synthetic track, which is numbers for
    /// five bands and no sound to cut a window from: what the band its
    /// middle lies in reads (D1330).
    fn synthetic_window(&self) -> [f32; 2] {
        let middle = (self.window.low() * self.window.high()).sqrt();
        let band = Band::ALL
            .into_iter()
            .find(|band| middle < band.edges().1)
            .unwrap_or(Band::High);
        self.band_slots
            .get(band.index())
            .copied()
            .unwrap_or_default()
            .map(|slot| {
                slot.and_then(|slot| self.frame.scalars.get(slot))
                    .copied()
                    .unwrap_or(0.0)
            })
    }

    /// Moves the frame's grid on by the beats it carries across a change of
    /// source, and the bar line with it: the downbeat is a beat of the
    /// analyser's own grid modulo four, so a carry that is not whole bars
    /// would put every bar line of the live source beside the music's
    /// (D1155).
    fn carry_grid(&mut self) {
        let carried = self.grid_offset();
        self.frame.grid_beats += carried;
        let [offset, confidence] = self.frame.downbeat;
        if confidence > 0.0 {
            self.frame.downbeat[0] = (f64::from(offset) + carried).rem_euclid(4.0) as f32;
        }
    }

    /// The whole beats the grid carries on across a change of source: the
    /// offset of `syn_BPMTwitcher`, which follows the grid.
    fn grid_offset(&self) -> f64 {
        self.clock_offsets
            .get(GRID_CLOCK)
            .map_or(0.0, |offset| f64::from(*offset))
    }

    /// Listens to the frame last produced for what happens once in the
    /// music, `dt` seconds after the last call. `new_song` is the song
    /// watch's answer. Called once a frame.
    pub fn listen(&mut self, dt: f32, new_song: bool) {
        self.ear.hear(dt, self.frame.heard());
        if new_song {
            self.ear.new_song();
        }
    }

    /// How many drops, breakdowns and new songs the run has heard.
    pub fn moments(&self) -> crate::react::Moments {
        self.ear.moments()
    }

    /// Replaces `self.frame` with the one from `delay` seconds ago, when a
    /// delay is set (P-22). The ring was allocated by [`Self::set_delay`]
    /// and `clone_from` reuses each frame's vectors, so nothing allocates
    /// here. Until the ring has a frame that old, the oldest is shown.
    fn apply_delay(&mut self) {
        if self.delay <= 0.0 || self.history.is_empty() {
            return;
        }
        let now = self.run_time;
        // One slot a frame, however many times the frame is asked for: the
        // show, each of its scenes and the song watch all ask, and a slot
        // each left the ring a third as long as the delay it is for (D1201).
        let len = self.history.len();
        let newest = (self.history_next + len - 1) % len;
        let again = self
            .history
            .get(newest)
            .is_some_and(|(at, _)| at.to_bits() == now.to_bits());
        let write = if again { newest } else { self.history_next };
        if let Some((at, slot)) = self.history.get_mut(write) {
            *at = now;
            slot.clone_from(&self.frame);
        }
        if !again {
            self.history_next = (self.history_next + 1) % len;
        }
        let wanted = now - f64::from(self.delay);
        // The newest slot at or before `wanted`, else the oldest written.
        let mut best: Option<(f64, usize)> = None;
        let mut oldest: Option<(f64, usize)> = None;
        for (index, (at, _)) in self.history.iter().enumerate() {
            if !at.is_finite() {
                continue;
            }
            if *at <= wanted && best.is_none_or(|(have, _)| *at > have) {
                best = Some((*at, index));
            }
            if oldest.is_none_or(|(have, _)| *at < have) {
                oldest = Some((*at, index));
            }
        }
        if let Some((_, index)) = best.or(oldest)
            && let Some((_, slot)) = self.history.get(index)
        {
            self.frame.clone_from(slot);
        }
    }

    /// Sets the delay of the audio against the picture, 0 to
    /// [`MAX_DELAY`] seconds, for a delayed PA or a capture chain (P-22).
    /// The ring of past frames is allocated here, on the control thread.
    pub fn set_delay(&mut self, seconds: f32) {
        self.delay = if seconds.is_finite() {
            seconds.clamp(0.0, MAX_DELAY)
        } else {
            0.0
        };
        if self.delay > 0.0 && self.history.is_empty() {
            self.history = (0..HISTORY)
                .map(|_| (f64::NEG_INFINITY, self.frame.clone()))
                .collect();
            self.history_next = 0;
        } else if self.delay <= 0.0 {
            self.history = Vec::new();
        }
    }

    /// The delay in seconds.
    pub fn delay(&self) -> f32 {
        self.delay
    }

    /// The device chosen.
    pub fn choice(&self) -> &DeviceChoice {
        &self.choice
    }

    /// Chooses the input the operator chose last time (D1203). At the
    /// start only, before [`Self::apply_pref`]. A device that is not
    /// plugged in is waited for like one that was lost (R-01).
    pub fn restore_device(&mut self, pref: &crate::prefs::AudioPref) {
        // Channels or a delay set for the default input, by a Strobe that
        // opened it unasked, say that it is the one in use (D1340).
        let set_up = || {
            let input = DeviceChoice::DefaultInput;
            (pref.device.is_empty() && pref.devices.contains_key(&choice_key(&input)))
                .then_some(input)
        };
        if let Some(choice) = choice_from_key(&pref.device).or_else(set_up) {
            self.select_device(choice);
        }
    }

    /// Puts back what was saved for the chosen device and the tempo source
    /// (P-20, P-22). Called at the start and when the device changes.
    pub fn apply_pref(&mut self, pref: &crate::prefs::AudioPref) {
        let device = pref.devices.get(&choice_key(&self.choice));
        self.set_channels(
            device
                .and_then(|device| ChannelPick::from_key(&device.channels))
                .unwrap_or_default(),
        );
        self.set_delay(device.map_or(0.0, |device| device.delay_ms as f32 / 1000.0));
        self.set_round_taps(pref.round_taps);
        let source = TempoSource::from_key(&pref.tempo_source).unwrap_or_default();
        // A tapped tempo is not saved, so what is saved cannot say it is in
        // force: a change of device does not lose it.
        if self.tempo_source != TempoSource::Tap || source != TempoSource::Auto {
            self.manual_bpm = in_tempo(pref.manual_bpm);
            self.set_tempo_source(source);
        }
        self.set_tempo_reading(TempoReading::from_key(&pref.tempo_reading).unwrap_or_default());
        self.set_response(pref.response());
        self.set_window(pref.window());
        self.set_drop_sensitivity(Sensitivity::from_key(&pref.drops).unwrap_or_default());
        self.set_song_sensitivity(Sensitivity::from_key(&pref.songs).unwrap_or_default());
        self.set_reactivity(pref.reactivity);
        self.set_speed(pref.speed);
    }

    /// Sets how levels and hits answer what is heard (D1230).
    pub fn set_response(&mut self, response: Response) {
        self.response = response.clamped();
        if let Some(capture) = &self.capture {
            capture.set_response(self.response);
        }
    }

    /// Puts the frequency window somewhere (D1330).
    pub fn set_window(&mut self, window: Window) {
        self.window = window;
        if let Some(capture) = &self.capture {
            capture.set_window(window);
        }
    }

    /// The frequency window.
    pub fn window(&self) -> Window {
        self.window
    }

    /// Chooses how readily a drop and a breakdown are called.
    pub fn set_drop_sensitivity(&mut self, sensitivity: Sensitivity) {
        self.drop_sensitivity = sensitivity;
        self.ear.set_sensitivity(sensitivity);
    }

    /// How readily a drop and a breakdown are called.
    pub fn drop_sensitivity(&self) -> Sensitivity {
        self.drop_sensitivity
    }

    /// Chooses how readily a new song is called.
    pub fn set_song_sensitivity(&mut self, sensitivity: Sensitivity) {
        self.song_sensitivity = sensitivity;
    }

    /// How readily a new song is called.
    pub fn song_sensitivity(&self) -> Sensitivity {
        self.song_sensitivity
    }

    /// Chooses which octave of the tempo to prefer when the music reads as
    /// both, say 87 and 174 BPM (P-25, D1130). Live capture only: the
    /// synthetic track is fixed at 120.
    pub fn set_tempo_reading(&mut self, reading: TempoReading) {
        self.tempo_reading = reading;
        if let Some(capture) = &self.capture {
            capture.set_tempo_reading(reading);
        }
    }

    /// The octave preferred.
    pub fn tempo_reading(&self) -> TempoReading {
        self.tempo_reading
    }

    /// Chooses which channels of the device are read (P-22).
    pub fn set_channels(&mut self, pick: ChannelPick) {
        self.channels = pick;
        if let Some(capture) = &self.capture {
            capture.set_channels(pick);
        }
    }

    /// The channels read.
    pub fn channels(&self) -> ChannelPick {
        self.channels
    }

    /// Chooses where the tempo comes from (P-20, D1364). Tap keeps the tempo
    /// there is until it is tapped; Auto and a MIDI clock let go of it.
    fn set_tempo_source(&mut self, source: TempoSource) {
        self.tempo_source = source;
        if let Some(capture) = &self.capture {
            capture.set_held_bpm(self.held_bpm());
            match source {
                TempoSource::Auto | TempoSource::MidiClock => capture.clear_manual_tempo(),
                TempoSource::Tap | TempoSource::Manual => {}
            }
        }
        self.follow_midi_clock(self.midi_bpm);
    }

    /// The operator chose where the tempo comes from. Manual starts at the
    /// tempo there is, so choosing it changes nothing until a number is set.
    pub fn choose_tempo_source(&mut self, source: TempoSource) {
        if source == TempoSource::Manual && self.tempo_source != source {
            let now = self.known_bpm();
            if self.source == Source::Live && now > 0.0 {
                self.manual_bpm = in_tempo(now);
            }
        }
        self.tempo_by_hand();
        self.set_tempo_source(source);
    }

    /// Holds the tempo at `bpm` (D1364).
    pub fn set_manual_bpm(&mut self, bpm: f32) {
        self.manual_bpm = in_tempo(bpm);
        self.tempo_by_hand();
        self.set_tempo_source(TempoSource::Manual);
    }

    /// Takes one step with the tempo (D1364). A step from a tempo nobody
    /// knows, or out of the range, does nothing.
    pub fn step_tempo(&mut self, step: TempoStep) {
        match step {
            TempoStep::Auto => self.choose_tempo_source(TempoSource::Auto),
            TempoStep::BeatOne => {
                // A followed clock says itself where its bar is.
                if let (Some(capture), Source::Live, false) =
                    (&self.capture, self.source, self.clock_leads())
                {
                    capture.sync_beat_in_bar(0.0);
                }
            }
            TempoStep::Slower | TempoStep::Faster | TempoStep::Halve | TempoStep::Double => {
                let now = if self.tempo_source == TempoSource::Manual {
                    self.manual_bpm
                } else {
                    self.known_bpm()
                };
                if let Some(bpm) = step.from(now) {
                    self.set_manual_bpm(bpm);
                }
            }
        }
    }

    /// Whether a tapped tempo is rounded to a whole BPM (D1364).
    pub fn set_round_taps(&mut self, round: bool) {
        self.round_taps = round;
        if let Some(capture) = &self.capture {
            capture.set_round_taps(round);
        }
    }

    /// Whether a tapped tempo is rounded to a whole BPM.
    pub fn round_taps(&self) -> bool {
        self.round_taps
    }

    /// The tempo held while the source is Manual.
    pub fn manual_bpm(&self) -> f32 {
        self.manual_bpm
    }

    /// The tempo the capture is to hold: the operator's number, while that
    /// is the source.
    fn held_bpm(&self) -> Option<f32> {
        (self.tempo_source == TempoSource::Manual).then_some(self.manual_bpm)
    }

    /// Whether a MIDI clock sets the tempo now.
    fn clock_leads(&self) -> bool {
        self.tempo_source == TempoSource::MidiClock && self.midi_bpm.is_some()
    }

    /// The tempo was changed by hand, which is no new song (D1201).
    fn tempo_by_hand(&mut self) {
        self.taps = self.taps.wrapping_add(1);
    }

    /// Says where in the bar a followed MIDI clock is now, every frame, so
    /// that the clock's grid stays on it (D1155). Not while another tempo
    /// source is chosen.
    pub fn follow_midi_beat(&mut self, beat_in_bar: Option<f32>) {
        if let (Some(beat), Some(capture), TempoSource::MidiClock) =
            (beat_in_bar, &self.capture, self.tempo_source)
        {
            capture.follow_beat_in_bar(beat);
        }
    }

    /// Puts the beat grid at `beat_in_bar` of the nearest bar when the tempo
    /// follows a MIDI clock: its Start or Song Position (P-20). Otherwise
    /// the clock is not ours to follow and nothing moves.
    pub fn sync_beat(&mut self, beat_in_bar: Option<f32>) {
        if let (Some(beat), Some(capture), TempoSource::MidiClock) =
            (beat_in_bar, &self.capture, self.tempo_source)
        {
            capture.sync_beat_in_bar(beat);
        }
    }

    /// Where the tempo comes from.
    pub fn tempo_source(&self) -> TempoSource {
        self.tempo_source
    }

    /// Hands over the tempo a MIDI clock is sending now, if one is. With
    /// the source set to the MIDI clock the live analyser holds it (the
    /// synthetic track is fixed at 120); otherwise it only shows in the
    /// panel. Called once a frame; the analyser is told only on a change
    /// of a hundredth.
    pub fn follow_midi_clock(&mut self, bpm: Option<f32>) {
        self.midi_bpm = bpm;
        if let Some(capture) = &self.capture {
            capture.set_external_bpm(bpm.filter(|_| self.tempo_source == TempoSource::MidiClock));
        }
    }

    /// Keeps the clocks continuous across a change of `source` (D701, P-09).
    /// At a switch each clock's offset becomes what was last shown less the
    /// new source's value, so it carries on from there; a beat clock's
    /// offset is rounded up to a whole beat, so the count never runs back
    /// and the beat stays on the beat. Allocates nothing.
    fn carry_clocks(&mut self, source: Source) {
        let switched = self.produced.is_some_and(|before| before != source);
        self.produced = Some(source);
        for (k, (_, beats)) in CLOCKS.iter().enumerate() {
            let Some(Some(slot)) = self.clock_slots.get(k).copied() else {
                continue;
            };
            let Some(value) = self.frame.scalars.get_mut(slot) else {
                continue;
            };
            let (Some(offset), Some(shown)) =
                (self.clock_offsets.get_mut(k), self.clock_shown.get_mut(k))
            else {
                continue;
            };
            if switched {
                let gap = *shown - *value;
                *offset = if *beats { gap.ceil() } else { gap };
            }
            *value += *offset;
            *shown = *value;
        }
    }

    /// The device a change of source is about: the open one, else the one
    /// that was last live.
    fn device_named(&self) -> String {
        self.status
            .device
            .clone()
            .or_else(|| self.live_device.clone())
            .unwrap_or_else(|| "unknown device".to_string())
    }

    /// Logs a change of source, once, and refreshes the label.
    fn announce(&mut self, source: Source) {
        self.announced = Some(source);
        self.read_status();
        let device = self.device_named();
        match source {
            Source::Live => {
                self.was_live = true;
                self.live_device.clone_from(&self.status.device);
                log::info!(
                    "live capture from {device} ({} Hz)",
                    self.status.sample_rate.unwrap_or_default()
                );
            }
            Source::Synthetic => {}
            Source::Silent => {
                let reason = self
                    .status
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "no input device".to_string());
                if self.was_live {
                    failure::report(
                        Failure::new(Subsystem::Audio, "capture")
                            .asset(&device)
                            .message(&reason)
                            .action("no sound is heard; capture retries in the background"),
                    );
                } else {
                    log::log!(
                        self.no_device_level(),
                        "no usable capture device ({reason}); no sound is heard, \
                         and it is retried in the background"
                    );
                }
            }
        }
    }

    /// Re-reads the capture's status for the status bar, at most twice a
    /// second. Call from the control window's path.
    pub fn refresh_status(&mut self, now: Instant) {
        if self.capture.is_none() {
            return;
        }
        if self
            .status_read
            .is_some_and(|read| now.duration_since(read) < STATUS_PERIOD)
        {
            return;
        }
        self.status_read = Some(now);
        self.read_status();
    }

    fn read_status(&mut self) {
        let Some(capture) = &self.capture else {
            return;
        };
        self.status = capture.status();
        self.label = match self.source {
            Source::Live => format!(
                "live: {}",
                self.status.device.as_deref().unwrap_or("input device")
            ),
            Source::Silent => match self.status.last_error {
                Some(_) => "no input device".to_string(),
                None => "opening the audio input...".to_string(),
            },
            Source::Synthetic => return,
        };
    }

    /// The active source.
    pub fn source(&self) -> Source {
        self.source
    }

    /// One line for the status bar.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The input's RMS in the latest frame, as the Audio panel's meter
    /// shows it (the phone's level meter too, D763).
    pub fn input_rms(&self) -> f32 {
        self.frame.energy[0]
    }

    /// The tempo in the latest frame, in BPM.
    pub fn bpm(&self) -> f32 {
        self.bpm_index
            .and_then(|index| self.frame.scalars.get(index))
            .copied()
            .unwrap_or_default()
    }

    /// The tempo to show a person: 0 until music, a tap or a clock has given
    /// one, since the 120 BPM the analyser starts at is nobody's (D1227).
    pub fn known_bpm(&self) -> f32 {
        if self.source == Source::Live
            && let Some(held) = self.held_bpm()
        {
            // The analyser has it a few frames later.
            return held;
        }
        let bpm = self.bpm();
        let started_at = (bpm - strobe_audio::BPM_DEFAULT).abs() < f32::EPSILON;
        let unsure = self.frame.scalar("syn_BPMConfidence").unwrap_or(0.0) <= 0.0;
        let told = self.clock_leads();
        if self.source != Source::Synthetic && started_at && unsure && !told {
            0.0
        } else {
            bpm
        }
    }

    // ------------------------------------------------------------ settings

    /// Switches the capture device. The analyser reopens on its next pass.
    pub fn select_device(&mut self, choice: DeviceChoice) {
        log::info!("input set to {choice:?}");
        self.choice = choice.clone();
        if let Some(capture) = &self.capture {
            capture.select_device(choice);
        } else if self.wants_capture && self.starting.is_none() {
            // Capture could not start at all: choosing an input tries again.
            self.start_capture();
        }
    }

    /// Sets the gain on levels and hits.
    pub fn set_reactivity(&mut self, gain: f32) {
        self.reactivity = in_gain(gain);
        self.push_gains();
    }

    /// Sets the gain on the time clocks.
    pub fn set_speed(&mut self, gain: f32) {
        self.speed = in_gain(gain);
        self.push_gains();
    }

    /// Sets the meta controls' reactivity and audio speed (D184). They
    /// multiply the audio panel's own gains, so the panel keeps working and
    /// a script's `meta/reactivity` write scales on top of it. Called every
    /// frame; the capture is only told when the product changes.
    pub fn set_meta_gains(&mut self, reactivity: f32, speed: f32) {
        let clean = |gain: f32| if gain.is_finite() { gain.max(0.0) } else { 1.0 };
        let gains = [clean(reactivity), clean(speed)];
        if gains != self.meta_gain {
            self.meta_gain = gains;
            self.push_gains();
        }
    }

    /// The gains the analyser runs with: the panel's times the meta's,
    /// clamped to the analyser's range.
    fn effective_gains(&self) -> [f32; 2] {
        let clamp = |gain: f32| gain.clamp(*GAIN.start(), *GAIN.end());
        [
            clamp(self.reactivity * self.meta_gain[0]),
            clamp(self.speed * self.meta_gain[1]),
        ]
    }

    /// Sends the effective gains to the capture if they changed.
    fn push_gains(&mut self) {
        let gains = self.effective_gains();
        if let Some(capture) = &self.capture
            && gains != self.pushed_gain
        {
            capture.set_reactivity(gains[0]);
            capture.set_audio_speed(gains[1]);
        }
        self.pushed_gain = gains;
    }

    /// The effective reactivity and speed gains, for tests and the panel.
    pub fn effective(&self) -> [f32; 2] {
        self.effective_gains()
    }

    /// Registers a tap-tempo tap. Only a live input has a tempo to set. The
    /// tempo is then the tapped one until another source is chosen, except
    /// that a MIDI clock being followed keeps it (D1364).
    pub fn tap(&mut self) {
        self.tap_takes_over();
        match (&self.capture, self.source) {
            (Some(capture), Source::Live) => capture.tap(),
            (Some(_) | None, Source::Live | Source::Synthetic | Source::Silent) => {
                log::info!("tap tempo needs a live audio input");
            }
        }
    }

    /// [`Self::tap`] for a tap that happened at `at` (a phone's, L-18).
    pub fn tap_at(&mut self, at: std::time::Instant) {
        self.tap_takes_over();
        match (&self.capture, self.source) {
            (Some(capture), Source::Live) => capture.tap_at(at),
            (Some(_) | None, Source::Live | Source::Synthetic | Source::Silent) => {
                log::info!("tap tempo needs a live audio input");
            }
        }
    }

    /// A tap was heard: it is where the tempo comes from now.
    fn tap_takes_over(&mut self) {
        self.tempo_by_hand();
        if self.source == Source::Live
            && matches!(self.tempo_source, TempoSource::Auto | TempoSource::Manual)
        {
            self.set_tempo_source(TempoSource::Tap);
        }
    }

    /// How many times the tempo was set by hand in this run. The song watch
    /// reads it: a tempo set by hand is not a new song (D1201).
    pub fn taps(&self) -> u32 {
        self.taps
    }

    /// Reads the device list again if capture just stopped working, so the
    /// operator can pick another device without leaving the page (P-18).
    /// A capture that has never run does not count: its first state is the
    /// fallback while it opens.
    fn refresh_on_failure(&mut self, state: Option<CaptureState>) {
        let state = if self.was_live || state == Some(CaptureState::Running) {
            state
        } else {
            None
        };
        if self.fail_watch.note(state) {
            log::info!("capture failed: reading the device list again");
            self.refresh_devices();
        }
    }

    /// Whether a live capture is the active source.
    pub fn is_live(&self) -> bool {
        self.source == Source::Live
    }

    /// What an NDI sender that carries the sound can send: the capture's tap
    /// while an input is open and heard, else the reason it has none, in
    /// words Settings shows (D1100). The synthetic track is numbers for the
    /// scenes, not a signal, so a run on it makes no sound to send.
    pub fn hearing(&self) -> crate::output::Hearing<'_> {
        use crate::output::Hearing;
        match (self.tap.as_ref(), self.source) {
            (Some(tap), Source::Live) => Hearing::Tap(tap),
            (Some(_), Source::Synthetic | Source::Silent) => {
                Hearing::Silent("no audio input is open")
            }
            (None, _) if !self.wants_capture => {
                Hearing::Silent("this run uses synthetic audio, which makes no sound")
            }
            (None, _) => Hearing::Silent("the audio input is still opening"),
        }
    }

    /// Whether capture was asked for (`--audio synthetic` says no).
    pub fn can_capture(&self) -> bool {
        self.wants_capture
    }

    /// What the audio panel shows and edits this frame.
    pub fn panel(&mut self) -> AudioPanel<'_> {
        let bpm = self.known_bpm();
        AudioPanel {
            source: &self.label,
            live: self.source == Source::Live,
            playing: self.frame.playing,
            response: &mut self.response,
            window: self.window,
            window_now: self.frame.window,
            spectrum: &self.frame.spectrum,
            sample_rate: self.frame.sample_rate,
            drops: self.drop_sensitivity,
            songs: self.song_sensitivity,
            can_capture: self.wants_capture,
            devices: &self.devices,
            choice: &self.choice,
            reactivity: &mut self.reactivity,
            speed: &mut self.speed,
            bpm,
            input_rms: self.frame.energy[0],
            channels: self.channels,
            delay: &mut self.delay,
            tempo_source: self.tempo_source,
            manual_bpm: self.manual_bpm,
            round_taps: self.round_taps,
            tempo_reading: self.tempo_reading,
            midi_bpm: self.midi_bpm,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn forced_synthetic_audio_is_a_function_of_the_run_clock() -> Result<()> {
        let mut input = AudioInput::new(false);
        let at_beat = input.frame_at(0.0).scalars.clone();
        let other_scene = input.frame_at(7.0).scalars.clone();
        assert_eq!(
            at_beat, other_scene,
            "every scene hears the same moment, whatever its own clock (D701)"
        );
        input.advance(0.25);
        let later = input.frame_at(0.0).scalars.clone();
        assert_ne!(at_beat, later, "the track moves with the run clock");
        assert_eq!(
            input.source(),
            Source::Synthetic,
            "no capture was asked for"
        );
        assert!(
            input.label().contains("synthetic"),
            "label: {}",
            input.label()
        );
        Ok(())
    }

    #[test]
    fn synthetic_audio_leaves_the_shadertoy_texture_to_its_spectrum() -> Result<()> {
        let mut input = AudioInput::new(false);
        input.frame.shadertoy.fill(200);
        let frame = input.frame_at(0.5);
        assert!(
            frame.shadertoy.is_empty(),
            "no stale or silent analyser bytes ({} left), so the player resamples the moving synthetic spectrum",
            frame.shadertoy.len()
        );
        assert!(
            frame.spectrum.iter().any(|texel| texel[0] > 0.0),
            "the spectrum it is resampled from moves"
        );
        Ok(())
    }

    /// The clocks of a frame, in [`CLOCKS`] order.
    fn clocks(input: &AudioInput) -> Vec<f32> {
        input
            .clock_slots
            .iter()
            .map(|slot| {
                slot.and_then(|i| input.frame.scalars.get(i).copied())
                    .unwrap_or(f32::NAN)
            })
            .collect()
    }

    #[test]
    fn every_clock_carries_on_across_live_to_synthetic_to_live_an_hour_in() -> Result<()> {
        // D701, P-09: an hour of synthetic audio, a "live" frame whose clocks
        // sit somewhere else entirely, then synthetic again. At each switch
        // every clock must move by less than a frame's step, a beat clock by
        // a whole beat at most, and never backwards.
        const FRAME: f32 = 1.0 / 60.0;
        let mut input = AudioInput::new(false);
        input.advance(3600.0);
        input.frame_at(0.0);
        let before_live = clocks(&input);

        // A live snapshot: every clock far from the synthetic track's.
        for (k, slot) in input.clock_slots.iter().enumerate() {
            if let Some(value) = slot.and_then(|i| input.frame.scalars.get_mut(i)) {
                *value = 12.345 + k as f32 * 100.0;
            }
        }
        input.carry_clocks(Source::Live);
        let live = clocks(&input);
        for (k, (name, beats)) in CLOCKS.iter().enumerate() {
            let (was, now) = (before_live[k], live[k]);
            assert!(
                now >= was,
                "{name} ran back across the switch: {was} -> {now}"
            );
            let limit = if *beats { 1.0 } else { FRAME };
            assert!(
                now - was <= limit,
                "{name} jumped {} at the switch to live",
                now - was
            );
            if *beats {
                let offset = input.clock_offsets[k];
                assert_eq!(
                    offset,
                    offset.round(),
                    "{name}'s offset is whole beats: {offset}"
                );
            }
        }

        // Back to synthetic a frame later.
        input.advance(FRAME);
        input.frame_at(0.0);
        let back = clocks(&input);
        for (k, (name, beats)) in CLOCKS.iter().enumerate() {
            let (was, now) = (live[k], back[k]);
            assert!(
                now >= was,
                "{name} ran back on the way back: {was} -> {now}"
            );
            let limit = if *beats { 1.0 } else { FRAME * 4.0 };
            assert!(
                now - was <= limit,
                "{name} jumped {} back to synthetic",
                now - was
            );
        }
        Ok(())
    }

    #[test]
    fn with_no_input_open_nothing_beats_and_the_clocks_stand() -> Result<()> {
        // D1227: the owner's first complaint was a beat nobody played.
        let mut input = AudioInput::new(false);
        input.advance(10.0);
        input.frame_at(0.0);
        input.source = Source::Silent;
        let index = |name: &str| SCALARS.iter().position(|scalar| *scalar == name);
        let mut clocks_at = None;
        for _ in 0..240 {
            input.advance(1.0 / 60.0);
            let frame = input.frame_at(0.0);
            assert!(!frame.playing, "nothing plays");
            for name in [
                "syn_Level",
                "syn_BassLevel",
                "syn_Hits",
                "syn_BassHits",
                "syn_OnBeat",
            ] {
                let value = index(name).and_then(|i| frame.scalars.get(i)).copied();
                assert_eq!(value, Some(0.0), "{name} with no input");
            }
            let now = clocks(&input);
            assert_eq!(clocks_at.get_or_insert_with(|| now.clone()), &now, "clocks");
        }
        assert_eq!(input.known_bpm(), 0.0, "and no tempo is shown for it");
        Ok(())
    }

    #[test]
    fn the_bar_line_is_carried_across_a_change_of_source_with_the_grid() -> Result<()> {
        // The synthetic track plays while the input opens, for any number of
        // beats; the live grid then carries on from its count.
        for seconds in [0.4_f32, 0.9, 1.4, 1.9, 2.4] {
            let mut input = AudioInput::new(false);
            input.frame_at(0.0);
            input.advance(seconds);
            input.frame_at(0.0);
            // The analyser: its grid at 9.25, its bars starting on beat 1 of
            // four, so 0.25 beats into a bar.
            for slot in input.clock_slots.iter().flatten() {
                if let Some(value) = input.frame.scalars.get_mut(*slot) {
                    *value = 0.0;
                }
            }
            input.frame.grid_beats = 9.25;
            input.frame.downbeat = [1.0, 0.9];
            input.carry_clocks(Source::Live);
            input.carry_grid();
            let frame = &input.frame;
            let into_bar = (frame.grid_beats - f64::from(frame.downbeat[0])).rem_euclid(4.0);
            anyhow::ensure!(
                (into_bar - 0.25).abs() < 1e-6 && (0.0..4.0).contains(&frame.downbeat[0]),
                "after {seconds} s of the synthetic track, {into_bar} beats into the bar: \
                 grid {}, downbeat {:?}",
                frame.grid_beats,
                frame.downbeat
            );
        }
        Ok(())
    }

    #[test]
    fn a_controller_run_does_not_warn_about_a_missing_input() -> Result<()> {
        assert!(
            AudioInput::new(false).no_device_level() == log::Level::Warn,
            "a show machine without an input is worth a warning"
        );
        assert!(
            AudioInput::new(false)
                .with_controller(true)
                .no_device_level()
                == log::Level::Info,
            "a controller does not need audio"
        );
        Ok(())
    }

    #[test]
    fn ambient_frames_keep_the_clocks_and_drop_the_beat() -> Result<()> {
        let index = |name: &str| SCALARS.iter().position(|scalar| *scalar == name);
        let (Some(hits), Some(on_beat), Some(level), Some(time), Some(bpm)) = (
            index("syn_BassHits"),
            index("syn_OnBeat"),
            index("syn_BassLevel"),
            index("syn_Time"),
            index("syn_BPM"),
        ) else {
            anyhow::bail!("the scalars this test reads exist");
        };
        let mut plain = AudioInput::new(false);
        let mut calm = AudioInput::new(false).with_ambient(true);
        let mut beat_seen = false;
        for step in 0..240 {
            let t = step as f32 / 60.0;
            // The synthetic track runs on the run clock (D701).
            if step > 0 {
                plain.advance(1.0 / 60.0);
                calm.advance(1.0 / 60.0);
            }
            let synthetic = plain.frame_at(t).scalars.clone();
            beat_seen |= synthetic[hits] > 0.1 || synthetic[on_beat] > 0.5;
            let frame = calm.frame_at(t);
            assert!(
                frame.scalars[hits] == 0.0 && frame.scalars[on_beat] == 0.0,
                "no hits or beat triggers at {t}"
            );
            assert!(
                (0.2..=0.5).contains(&frame.scalars[level]),
                "levels are a gentle swell at {t}: {}",
                frame.scalars[level]
            );
            assert!(
                frame.scalars[time] > 0.0 || step == 0,
                "the clock runs at {t}"
            );
            assert!(
                frame.scalars[bpm] == synthetic[bpm],
                "the tempo is the synthetic track's at {t}"
            );
        }
        assert!(beat_seen, "the plain synthetic track does have a beat");
        Ok(())
    }

    #[test]
    fn synthetic_frames_carry_textures_and_the_tempo() -> Result<()> {
        let mut input = AudioInput::new(false);
        let frame = input.frame_at(1.3);
        assert!(
            frame.spectrum.iter().flatten().any(|v| *v > 0.0),
            "the synthetic spectrum is not silent"
        );
        assert!(
            frame.level_trail.iter().flatten().any(|v| *v > 0.0),
            "nor is the trail"
        );
        assert!((input.bpm() - 120.0).abs() < 1e-3, "bpm {}", input.bpm());
        Ok(())
    }

    #[test]
    fn gains_are_clamped_to_the_analysers_range() -> Result<()> {
        let mut input = AudioInput::new(false);
        input.set_reactivity(9.0);
        input.set_speed(-1.0);
        let panel = input.panel();
        assert!((*panel.reactivity - 4.0).abs() < f32::EPSILON, "reactivity");
        assert!(panel.speed.abs() < f32::EPSILON, "speed");
        Ok(())
    }

    #[test]
    fn meta_gains_multiply_the_panels_and_stay_in_range() -> Result<()> {
        let mut input = AudioInput::new(false);
        input.set_reactivity(1.5);
        input.set_speed(2.0);
        input.set_meta_gains(2.0, 0.5);
        assert_eq!(input.effective(), [3.0, 1.0], "product of panel and meta");
        input.set_meta_gains(2.0, 9.0);
        assert_eq!(input.effective()[1], 4.0, "clamped to the analyser's range");
        input.set_meta_gains(f32::NAN, -1.0);
        assert_eq!(
            input.effective(),
            [1.5, 0.0],
            "NaN is neutral, negative is zero"
        );
        Ok(())
    }

    #[test]
    fn ambient_clocks_run_smoothly_hours_into_a_show() -> Result<()> {
        // A clock that jumps on the beat is a beat. Scenes drive motion
        // from these, so in ambient they must glide, an hour in as at the
        // start: no step between frames larger than a few frames' worth.
        const CLOCKS: &[&str] = &[
            "syn_Time",
            "syn_BassTime",
            "syn_MidTime",
            "syn_MidHighTime",
            "syn_HighTime",
            "syn_CurvedTime",
            "syn_BeatTime",
        ];
        let mut calm = AudioInput::new(false).with_ambient(true);
        for start in [0.0_f32, 3600.0, 4.0 * 3600.0] {
            let mut previous = calm.frame_at(start).scalars.clone();
            for step in 1..=120 {
                let t = start + step as f32 / 60.0;
                let frame = calm.frame_at(t);
                for name in CLOCKS {
                    let Some(index) = SCALARS.iter().position(|scalar| scalar == name) else {
                        anyhow::bail!("{name} is a scalar");
                    };
                    let moved = frame.scalars[index] - previous[index];
                    assert!(
                        (0.0..0.1).contains(&moved),
                        "{name} moved {moved} in one frame at {t} s"
                    );
                }
                previous.clone_from(&frame.scalars);
            }
        }
        Ok(())
    }

    #[test]
    fn a_device_chosen_while_capture_is_opening_is_used() -> Result<()> {
        // Opening capture runs on a thread and can take seconds on WASAPI.
        // A device picked in Settings meanwhile must reach the capture once
        // it arrives, not be shown as chosen and silently ignored.
        const ID: &str = "strobe-test-no-such-device";
        let mut input = AudioInput::new(true);
        input.select_device(DeviceChoice::ById(ID.to_string()));
        let deadline = Instant::now() + Duration::from_secs(20);
        while input.capture.is_none() && Instant::now() < deadline {
            input.frame_at(0.0);
            std::thread::sleep(Duration::from_millis(10));
        }
        let Some(capture) = &input.capture else {
            anyhow::bail!("capture never started");
        };
        // The worker reopens on its next pass (10 ms); allow it a few.
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut error = None;
        while Instant::now() < deadline {
            error = capture.status().last_error;
            if error.as_deref().is_some_and(|text| text.contains(ID)) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        anyhow::bail!("the capture never tried the chosen device; last error {error:?}")
    }

    #[test]
    fn the_delay_is_as_long_when_a_frame_is_asked_for_more_than_once() -> Result<()> {
        let beat = |input: &mut AudioInput| -> Result<f32> {
            let at = SCALARS
                .iter()
                .position(|name| *name == "syn_BeatTime")
                .ok_or_else(|| anyhow::anyhow!("no beat time"))?;
            input
                .frame_at(0.0)
                .scalars
                .get(at)
                .copied()
                .ok_or_else(|| anyhow::anyhow!("no beat time in the frame"))
        };
        // A playlist at 144 Hz: the show, its scene and the song watch each
        // ask for the frame.
        let step = 1.0 / 144.0;
        let mut late = AudioInput::new(false);
        late.set_delay(0.5);
        for _ in 0..300 {
            late.advance(step);
            for _ in 0..3 {
                late.frame_at(0.0);
            }
        }
        // Half a second at 144 Hz is 72 frames.
        let mut reference = AudioInput::new(false);
        for _ in 0..(300 - 72) {
            reference.advance(step);
        }
        let want = beat(&mut reference)?;
        let got = beat(&mut late)?;
        assert!(
            (want - got).abs() < 0.05,
            "the delayed beat clock {got} is the one from 0.5 s ago {want}"
        );
        Ok(())
    }

    #[test]
    fn a_delayed_frame_is_the_one_from_that_long_ago() -> Result<()> {
        let beat = |input: &mut AudioInput| -> Result<f32> {
            let at = SCALARS
                .iter()
                .position(|name| *name == "syn_BeatTime")
                .ok_or_else(|| anyhow::anyhow!("no beat time"))?;
            input
                .frame_at(0.0)
                .scalars
                .get(at)
                .copied()
                .ok_or_else(|| anyhow::anyhow!("no beat time in the frame"))
        };
        let step = 1.0 / 60.0;
        let mut late = AudioInput::new(false);
        late.set_delay(0.3);
        for _ in 0..120 {
            late.advance(step);
            late.frame_at(0.0);
        }
        // 0.3 s at 60 Hz is 18 frames: the same track, 18 steps shorter.
        let mut reference = AudioInput::new(false);
        for _ in 0..(120 - 18) {
            reference.advance(step);
        }
        let want = beat(&mut reference)?;
        let got = beat(&mut late)?;
        assert!(
            (want - got).abs() < 0.05,
            "the delayed beat clock {got} is the one from 0.3 s ago {want}"
        );
        late.set_delay(0.0);
        assert_eq!(late.delay(), 0.0, "and the delay can be removed");
        Ok(())
    }

    #[test]
    fn a_capture_that_fails_reads_the_device_list_again_once() -> Result<()> {
        // A fake device: it runs, breaks, falls back, comes back, breaks.
        let mut watch = FailWatch::default();
        let told: Vec<bool> = [
            Some(CaptureState::Recovering),
            Some(CaptureState::Running),
            Some(CaptureState::Recovering),
            Some(CaptureState::SilentFallback),
            Some(CaptureState::Running),
            Some(CaptureState::SilentFallback),
        ]
        .into_iter()
        .map(|state| watch.note(state))
        .collect();
        assert_eq!(
            told,
            [true, false, true, false, false, true],
            "told on each turn from working to broken, not while it stays broken"
        );
        assert!(!watch.note(None), "no capture says nothing");

        // The input acts on it: a device that worked and then failed.
        let mut input = AudioInput::new(false);
        input.was_live = true;
        input.refresh_on_failure(Some(CaptureState::Running));
        assert!(input.listing.is_none(), "a working device lists nothing");
        input.refresh_on_failure(Some(CaptureState::Recovering));
        assert!(input.listing.is_some(), "the failure starts a new listing");
        // The capture has forgotten the device by the time its loss is told.
        input.live_device = Some("USB mixer".to_string());
        input.status.device = None;
        assert_eq!(input.device_named(), "USB mixer", "the report names it");
        // One that never worked is the fallback while it opens: no listing.
        let mut opening = AudioInput::new(false);
        opening.refresh_on_failure(Some(CaptureState::SilentFallback));
        assert!(
            opening.listing.is_none(),
            "an opening device is not a failure"
        );
        Ok(())
    }

    #[test]
    fn a_capture_that_opens_after_the_settings_are_applied_is_given_them() -> Result<()> {
        let mut input = AudioInput::new(false);
        input.apply_pref(&crate::prefs::AudioPref {
            tempo_reading: "slower".to_string(),
            ..Default::default()
        });
        let (sender, receiver) = std::sync::mpsc::channel();
        let capture = Capture::start_resilient(strobe_audio::capture::CaptureConfig {
            device: DeviceChoice::ById("no-such-device".to_owned()),
            layout: Layout::default(),
        })?;
        sender
            .send(Ok(capture))
            .map_err(|_| anyhow::anyhow!("the receiver is gone"))?;
        input.starting = Some(receiver);
        input.poll_threads();
        let capture = input
            .capture
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("the capture was not taken up"))?;
        assert_eq!(
            capture.tempo_reading(),
            TempoReading::Slower,
            "the new capture has the saved reading"
        );
        Ok(())
    }

    #[test]
    fn the_tempo_reading_is_saved_by_name_and_applied_from_the_settings() {
        for reading in TempoReading::ALL {
            assert_eq!(
                TempoReading::from_key(reading.key()),
                Some(reading),
                "{reading:?}"
            );
        }
        let mut input = AudioInput::new(false);
        assert_eq!(input.tempo_reading(), TempoReading::Auto, "automatic first");
        let pref = crate::prefs::AudioPref {
            tempo_reading: "faster".to_string(),
            ..Default::default()
        };
        input.apply_pref(&pref);
        assert_eq!(input.tempo_reading(), TempoReading::Faster, "from the file");
        input.apply_pref(&crate::prefs::AudioPref::default());
        assert_eq!(
            input.tempo_reading(),
            TempoReading::Auto,
            "no entry is automatic"
        );
    }

    #[test]
    fn the_tempo_goes_from_tap_to_manual_and_back_to_the_music() -> Result<()> {
        let mut input = AudioInput::new(false);
        input.capture = Some(Capture::start_resilient(
            strobe_audio::capture::CaptureConfig {
                device: DeviceChoice::ById("no-such-device".to_owned()),
                layout: Layout::default(),
            },
        )?);
        input.source = Source::Live;
        let held = |input: &AudioInput| input.capture.as_ref().and_then(Capture::held_bpm);

        input.tap();
        assert_eq!(input.tempo_source(), TempoSource::Tap, "a tap takes over");
        assert_eq!(held(&input), None, "and holds nothing until the second");

        input.set_manual_bpm(127.6);
        assert_eq!(input.tempo_source(), TempoSource::Manual, "a number is set");
        assert_eq!(held(&input), Some(127.6), "and held");
        assert!(
            (input.known_bpm() - 127.6).abs() < 0.01,
            "and shown at once"
        );

        for (step, bpm) in [
            (TempoStep::Faster, 128.0),
            (TempoStep::Slower, 127.0),
            (TempoStep::Halve, 63.5),
            (TempoStep::Halve, 63.5),
            (TempoStep::Double, 127.0),
        ] {
            input.step_tempo(step);
            assert_eq!(held(&input), Some(bpm), "{step:?}");
        }

        let before = input.taps();
        input.step_tempo(TempoStep::Auto);
        assert_eq!(input.tempo_source(), TempoSource::Auto, "back to the music");
        assert_eq!(held(&input), None, "nothing is held");
        assert_ne!(input.taps(), before, "and it is no new song");

        // A tapped tempo survives a change of device, whose settings are read
        // from the file, where a tap is never saved.
        input.tap();
        input.apply_pref(&crate::prefs::AudioPref::default());
        assert_eq!(input.tempo_source(), TempoSource::Tap, "the tap is kept");

        // A clock that is followed keeps the tempo when it is tapped.
        input.choose_tempo_source(TempoSource::MidiClock);
        input.follow_midi_clock(Some(126.0));
        input.tap();
        assert_eq!(input.tempo_source(), TempoSource::MidiClock, "the clock");
        Ok(())
    }

    #[test]
    fn a_manual_tempo_is_given_to_a_capture_that_opens_later() -> Result<()> {
        let mut input = AudioInput::new(false);
        input.apply_pref(&crate::prefs::AudioPref {
            tempo_source: "manual".to_string(),
            manual_bpm: 9000.0,
            round_taps: true,
            ..Default::default()
        });
        assert_eq!(input.manual_bpm(), BPM_MAX, "a damaged file is in range");
        input.manual_bpm = 140.0;
        let (sender, receiver) = std::sync::mpsc::channel();
        let capture = Capture::start_resilient(strobe_audio::capture::CaptureConfig {
            device: DeviceChoice::ById("no-such-device".to_owned()),
            layout: Layout::default(),
        })?;
        sender
            .send(Ok(capture))
            .map_err(|_| anyhow::anyhow!("the receiver is gone"))?;
        input.starting = Some(receiver);
        input.poll_threads();
        let held = input.capture.as_ref().and_then(Capture::held_bpm);
        assert_eq!(held, Some(140.0), "the capture holds the saved tempo");
        Ok(())
    }

    #[test]
    fn the_tempo_source_and_the_device_files_are_named() {
        for source in TempoSource::ALL {
            assert_eq!(
                TempoSource::from_key(source.key()),
                Some(source),
                "{source:?}"
            );
        }
        assert_eq!(
            choice_key(&DeviceChoice::ById("x".to_string())),
            "id:x",
            "a device is filed by its id"
        );
    }

    #[test]
    fn the_input_chosen_last_time_is_chosen_again_at_the_next_start() {
        for choice in [
            DeviceChoice::DefaultInput,
            DeviceChoice::DefaultLoopback,
            DeviceChoice::ById("{0.0.1.00000000}.{usb-interface}".to_string()),
        ] {
            assert_eq!(
                choice_from_key(&choice_key(&choice)),
                Some(choice.clone()),
                "{choice:?} comes back from its key"
            );
            let pref = crate::prefs::AudioPref {
                device: choice_key(&choice),
                ..Default::default()
            };
            let mut input = AudioInput::new(false);
            input.restore_device(&pref);
            assert_eq!(input.choice(), &choice, "and is the input again");
        }
        let mut input = AudioInput::new(false);
        for key in ["", "id:", "nonsense"] {
            input.restore_device(&crate::prefs::AudioPref {
                device: key.to_string(),
                ..Default::default()
            });
            assert_eq!(
                input.choice(),
                &FIRST_CHOICE,
                "`{key}` leaves what a new Strobe opens"
            );
        }
        let mut pref = crate::prefs::AudioPref::default();
        pref.devices.insert(
            choice_key(&DeviceChoice::DefaultInput),
            crate::prefs::DevicePref::default(),
        );
        input.restore_device(&pref);
        assert_eq!(
            input.choice(),
            &DeviceChoice::DefaultInput,
            "a default input that was set up is kept, though it was never picked"
        );
    }

    #[test]
    fn tapping_without_a_live_input_is_harmless() -> Result<()> {
        let mut input = AudioInput::new(false);
        input.tap();
        assert_eq!(input.source(), Source::Synthetic, "still synthetic");
        Ok(())
    }

    #[test]
    fn every_audio_setting_is_saved_and_applied_at_the_next_start() -> Result<()> {
        // D1230. Reactivity and speed were lost at every restart.
        let response = Response {
            room: strobe_audio::response::RoomNoise::Heard,
            bands: [0.5, 0.75, 1.25, 1.5],
            rise: 0.1,
            fall: 0.6,
            hit_fade: 0.3,
            contrast: 0.4,
        };
        let mut pref = crate::prefs::AudioPref {
            reactivity: 1.5,
            speed: 0.5,
            drops: "high".to_string(),
            songs: "low".to_string(),
            ..Default::default()
        };
        pref.set_response(response);
        let window = Window::new(180.0, 900.0);
        pref.set_window(window);
        let read: crate::prefs::AudioPref = toml::from_str(&toml::to_string(&pref)?)?;
        let mut input = AudioInput::new(false);
        input.apply_pref(&read);
        assert_eq!(input.response, response, "levels and hits");
        assert_eq!(input.window(), window, "the frequency window");
        assert_eq!(input.drop_sensitivity(), Sensitivity::High, "drops");
        assert_eq!(input.song_sensitivity(), Sensitivity::Low, "songs");
        assert_eq!((input.reactivity, input.speed), (1.5, 0.5), "gains");
        Ok(())
    }

    #[test]
    fn an_older_or_damaged_audio_section_leaves_the_defaults() -> Result<()> {
        let mut input = AudioInput::new(false);
        input.apply_pref(&toml::from_str("tempo_source = \"audio\"")?);
        assert_eq!(input.response, Response::default(), "older");
        assert_eq!((input.reactivity, input.speed), (1.0, 1.0), "older gains");
        let damaged = "reactivity = nan\nspeed = 900.0\nfall = nan\nbands = [9.0, -2.0, 1.0, 1.0]\ndrops = \"huh\"";
        input.apply_pref(&toml::from_str(damaged)?);
        assert_eq!(input.response.bands, [2.0, 0.0, 1.0, 1.0], "in range");
        assert_eq!(input.response.fall, Response::default().fall, "no number");
        assert_eq!((input.reactivity, input.speed), (1.0, *GAIN.end()), "gains");
        assert_eq!(
            input.drop_sensitivity(),
            Sensitivity::Normal,
            "no such word"
        );
        Ok(())
    }
}

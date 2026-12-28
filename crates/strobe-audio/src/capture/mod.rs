// ============================================================================
// Module:       strobe_audio::capture
// Description:  Live audio: device enumeration, a cpal input stream, an
//               analysis thread, and a wait-free handle for the render loop.
//
// Dependencies: cpal, libpulse-binding (Linux), rtrb, arc-swap, thiserror,
//               log; crate::analyzer
// ============================================================================

//! Live capture.
//!
//! ```text
//! audio callback  --rtrb ring-->  analysis thread  --ArcSwap-->  render thread
//! (CPAL or sound server, mono)    (~100 Hz Analyzer)             (Capture::latest)
//! ```
//!
//! The render thread never waits on audio. [`Capture::latest`] is one
//! atomic pointer load; a stale frame for a tick is preferable to a late
//! frame on the projector. The audio callback only converts, averages
//! channels and pushes into a lock-free ring (see [`device`]). Everything
//! else happens on the analysis thread (see the `worker` module), which
//! also recovers from device loss.
//!
//! # No device is not an error to live with
//!
//! A laptop with the microphone disabled, a docked machine with the dock
//! gone, a CI runner: none of them may stop the show. [`Capture::start`]
//! reports a missing device as an `Err` so a caller that wants to tell the
//! user can; [`Capture::start_resilient`] always returns a handle, serves
//! silent frames, and keeps retrying in the background.
//!
//! # Controls
//!
//! Reactivity, audio speed, tap tempo, nudge, and device selection are
//! methods on [`Capture`]. They write atomics the worker reads on its next
//! pass, so a UI thread can call them freely.

mod device;
#[cfg(test)]
mod loss;
#[cfg(target_os = "linux")]
mod pulse;
mod tap;
mod watchdog;
mod worker;

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;

pub use device::{ChannelPick, DeviceChoice, DeviceInfo, DeviceKind, list_devices};
pub use tap::{
    AudioTap, MAX_CHANNELS, MAX_CHUNK_FRAMES, TapChunk, TapFeed, pair as audio_tap_pair,
};

use crate::analyzer::Analyzer;
use crate::frame::{AudioFrame, Layout};
use crate::response::Response;
use crate::tempo::TempoReading;
use crate::window::Window;
use worker::Shared;

/// How long [`Capture::start`] waits for the first open attempt. WASAPI can
/// take a second or two to activate a device.
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);

/// A tap time value meaning "no tap pending".
const NO_TAP: u64 = u64::MAX;

/// No grid sync pending.
const NO_SYNC: u32 = u32::MAX;

/// Why capture could not start.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    /// There is no capture device on this machine.
    #[error("no audio capture device is available")]
    NoDevice,
    /// The named device is not present.
    #[error("audio device `{0}` was not found")]
    DeviceNotFound(String),
    /// The audio host could not enumerate devices.
    #[error("audio host error: {0}")]
    Host(String),
    /// The device delivers a sample format this crate does not read.
    #[error("unsupported sample format {0}")]
    UnsupportedFormat(String),
    /// The stream could not be built or started.
    #[error("could not open the audio stream: {0}")]
    Stream(String),
    /// The analysis thread could not be started.
    #[error("could not start the analysis thread: {0}")]
    Thread(String),
}

/// Where the capture pipeline is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptureState {
    /// A device is open and delivering samples.
    Running,
    /// Opening or re-opening a device.
    Recovering,
    /// No device; serving silence and retrying.
    #[default]
    SilentFallback,
}

impl CaptureState {
    /// The state as stored in an atomic.
    pub(crate) fn to_u8(self) -> u8 {
        match self {
            Self::Running => 0,
            Self::Recovering => 1,
            Self::SilentFallback => 2,
        }
    }

    /// The state from its atomic encoding; anything unknown is the safe
    /// fallback.
    fn from_u8(value: u8) -> Self {
        match value {
            0 => Self::Running,
            1 => Self::Recovering,
            _ => Self::SilentFallback,
        }
    }
}

/// A snapshot of the pipeline for a settings panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaptureStatus {
    /// Pipeline state.
    pub state: CaptureState,
    /// Name of the open device, if any.
    pub device: Option<String>,
    /// Its sample rate in Hz.
    pub sample_rate: Option<u32>,
    /// Why the last open attempt failed, if it did.
    pub last_error: Option<String>,
}

/// What to capture and how the output is sized.
#[derive(Clone, Debug, Default)]
pub struct CaptureConfig {
    /// The device to open.
    pub device: DeviceChoice,
    /// Texture sizes of the published frames.
    pub layout: Layout,
}

/// A window's two edges in one word.
fn window_bits(window: Window) -> u64 {
    (u64::from(window.low().to_bits()) << 32) | u64::from(window.high().to_bits())
}

/// The inverse of [`window_bits`].
fn window_from_bits(bits: u64) -> Window {
    Window::new(
        f32::from_bits((bits >> 32) as u32),
        f32::from_bits(bits as u32),
    )
}

/// Operator controls shared with the worker.
pub(crate) struct Controls {
    /// The channels to read, as [`ChannelPick::to_bits`]; shared with the
    /// audio callback.
    pub(crate) channels: Arc<AtomicU32>,
    /// Reactivity gain, as `f32` bits.
    reactivity: AtomicU32,
    /// How levels and hits answer (D1230).
    response: ArcSwap<Response>,
    /// The frequency window's edges in Hz, two `f32`s in one word so that a
    /// move sets both at once (D1330).
    window: AtomicU64,
    /// Audio-speed gain, as `f32` bits.
    audio_speed: AtomicU32,
    /// Microseconds since the capture epoch of an unprocessed tap.
    tap_micros: AtomicU64,
    /// BPM nudge accumulated since the worker last looked, in hundredths.
    nudge_centi: AtomicI32,
    /// Set to hand the tempo back to the estimator.
    clear_manual: AtomicBool,
    /// The preferred tempo octave, as [`TempoReading::to_bits`].
    tempo_reading: AtomicU8,
    /// A tempo from an outside clock in hundredths of a BPM, 0 for none.
    external_centi: AtomicU32,
    /// The tempo the operator set in hundredths of a BPM, 0 for none (D1364).
    held_centi: AtomicU32,
    /// Whether a tapped tempo is rounded to a whole BPM (D1364).
    round_taps: AtomicBool,
    /// A beat in the bar (thousandths) to put the grid at, or `NO_SYNC`.
    sync_milli: AtomicU32,
    /// Where in the bar an outside clock is now (thousandths), or `NO_SYNC`.
    follow_milli: AtomicU32,
    /// The instant tap times are measured from.
    epoch: Instant,
}

impl Controls {
    /// Neutral controls.
    fn new() -> Self {
        Self {
            channels: Arc::new(AtomicU32::new(ChannelPick::All.to_bits())),
            reactivity: AtomicU32::new(1.0_f32.to_bits()),
            response: ArcSwap::from_pointee(Response::default()),
            window: AtomicU64::new(window_bits(Window::default())),
            audio_speed: AtomicU32::new(1.0_f32.to_bits()),
            tap_micros: AtomicU64::new(NO_TAP),
            nudge_centi: AtomicI32::new(0),
            clear_manual: AtomicBool::new(false),
            tempo_reading: AtomicU8::new(TempoReading::Auto.to_bits()),
            external_centi: AtomicU32::new(0),
            held_centi: AtomicU32::new(0),
            round_taps: AtomicBool::new(false),
            sync_milli: AtomicU32::new(NO_SYNC),
            follow_milli: AtomicU32::new(NO_SYNC),
            epoch: Instant::now(),
        }
    }

    /// Applies pending controls to `analyzer`. Worker thread only.
    pub(crate) fn apply(&self, analyzer: &mut Analyzer) {
        analyzer.set_reactivity(f32::from_bits(self.reactivity.load(Ordering::Relaxed)));
        analyzer.set_response(**self.response.load());
        analyzer.set_window(window_from_bits(self.window.load(Ordering::Relaxed)));
        analyzer.set_audio_speed(f32::from_bits(self.audio_speed.load(Ordering::Relaxed)));
        analyzer.set_tempo_reading(TempoReading::from_bits(
            self.tempo_reading.load(Ordering::Relaxed),
        ));
        if self.clear_manual.swap(false, Ordering::AcqRel) {
            analyzer.clear_manual_tempo();
        }
        let external = self.external_centi.load(Ordering::Relaxed);
        let held = self.held_centi.load(Ordering::Relaxed);
        if external != 0 {
            analyzer.set_bpm(external as f32 / 100.0);
        } else if held != 0 {
            analyzer.hold_bpm(held as f32 / 100.0);
        }
        analyzer.set_round_taps(self.round_taps.load(Ordering::Relaxed));
        let sync = self.sync_milli.swap(NO_SYNC, Ordering::AcqRel);
        if sync != NO_SYNC {
            analyzer.sync_beat_in_bar(f64::from(sync) / 1000.0);
        }
        let follow = self.follow_milli.swap(NO_SYNC, Ordering::AcqRel);
        if follow != NO_SYNC {
            analyzer.follow_beat_in_bar(f64::from(follow) / 1000.0);
        }
        let tap = self.tap_micros.swap(NO_TAP, Ordering::AcqRel);
        if tap != NO_TAP {
            analyzer.tap(tap as f64 / 1.0e6);
        }
        let nudge = self.nudge_centi.swap(0, Ordering::AcqRel);
        if nudge != 0 {
            analyzer.nudge_bpm(nudge as f32 / 100.0);
        }
    }
}

/// A running capture pipeline. Dropping it stops the thread and closes the
/// device.
pub struct Capture {
    /// State shared with the worker.
    shared: Arc<Shared>,
    /// The analysis thread.
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// Starts capturing, failing if the device cannot be opened.
    ///
    /// Blocks for the duration of the first open attempt (milliseconds on
    /// most hosts, up to [`OPEN_TIMEOUT`]). Call it from a startup or
    /// settings path, never from the render loop.
    pub fn start(config: CaptureConfig) -> Result<Self, CaptureError> {
        Self::spawn(config, true)
    }

    /// Starts the pipeline whether or not a device opens.
    ///
    /// Without a device the handle serves silent frames, its status reads
    /// [`CaptureState::SilentFallback`] with the reason in `last_error`,
    /// and the worker retries every two seconds, so a device plugged in
    /// later is picked up.
    pub fn start_resilient(config: CaptureConfig) -> Result<Self, CaptureError> {
        Self::spawn(config, false)
    }

    /// Builds the shared state and the worker thread.
    fn spawn(config: CaptureConfig, strict: bool) -> Result<Self, CaptureError> {
        Self::spawn_with(config, strict, device::open)
    }

    /// [`Self::spawn`] with the way a device is opened supplied, so the
    /// loss tests can inject a device that goes away and comes back.
    fn spawn_with(
        config: CaptureConfig,
        strict: bool,
        open: impl FnMut(
            &DeviceChoice,
            &Arc<AtomicU32>,
            &Arc<tap::Gate>,
        ) -> Result<device::Opened, CaptureError>
        + Send
        + 'static,
    ) -> Result<Self, CaptureError> {
        let layout = config.layout.clamped();
        let (audio_tap, writer, gate) = tap::queue();
        let shared = Arc::new(Shared {
            latest: ArcSwap::from_pointee(AudioFrame::silent(layout)),
            stop: AtomicBool::new(false),
            state: AtomicU8::new(CaptureState::SilentFallback.to_u8()),
            controls: Controls::new(),
            pending_choice: Mutex::new(None),
            status: Mutex::new(CaptureStatus::default()),
            tap: audio_tap,
        });
        let (sender, receiver) = std::sync::mpsc::channel();
        let for_thread = Arc::clone(&shared);
        let device = config.device;
        let thread = std::thread::Builder::new()
            .name("strobe-audio".to_owned())
            .spawn(move || {
                worker::run(
                    &for_thread,
                    open,
                    device,
                    layout,
                    strict,
                    (writer, gate),
                    sender,
                )
            })
            .map_err(|e| CaptureError::Thread(e.to_string()))?;
        let capture = Self {
            shared,
            thread: Some(thread),
        };
        match receiver.recv_timeout(OPEN_TIMEOUT) {
            Ok(Ok(())) => Ok(capture),
            Ok(Err(error)) if strict => Err(error),
            Ok(Err(_)) | Err(_) => Ok(capture),
        }
    }

    /// The most recent frame. Wait-free; safe to call every render frame.
    pub fn latest(&self) -> Arc<AudioFrame> {
        self.shared.latest.load_full()
    }

    /// Copies the most recent frame into `destination`, reusing its
    /// allocation. Wait-free and allocation-free once `destination` has the
    /// right size.
    pub fn snapshot_into(&self, destination: &mut AudioFrame) {
        destination.clone_from(&self.shared.latest.load());
    }

    /// The tap that hands what the device hears, every channel at its own
    /// rate, to a sender (D1100). Switched off until a host asks.
    pub fn audio_tap(&self) -> AudioTap {
        self.shared.tap.clone()
    }

    /// The pipeline state, without taking a lock.
    pub fn state(&self) -> CaptureState {
        CaptureState::from_u8(self.shared.state.load(Ordering::Acquire))
    }

    /// A fuller status. Takes a lock the worker holds only briefly; meant
    /// for a settings panel, not the render loop.
    pub fn status(&self) -> CaptureStatus {
        self.shared
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Switches to another device. The worker reopens on its next pass.
    pub fn select_device(&self, choice: DeviceChoice) {
        *self
            .shared
            .pending_choice
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(choice);
    }

    /// Chooses which channels of the device are read (P-22). Takes effect
    /// within one audio buffer, without reopening the device.
    pub fn set_channels(&self, pick: ChannelPick) {
        self.shared
            .controls
            .channels
            .store(pick.to_bits(), Ordering::Relaxed);
    }

    /// Sets the gain on levels and hits (see [`Analyzer::set_reactivity`]).
    pub fn set_reactivity(&self, gain: f32) {
        self.shared
            .controls
            .reactivity
            .store(gain.to_bits(), Ordering::Relaxed);
    }

    /// Sets how levels and hits answer (see [`Analyzer::set_response`]).
    pub fn set_response(&self, response: Response) {
        self.shared.controls.response.store(Arc::new(response));
    }

    /// Sets the frequency window (see [`Analyzer::set_window`]).
    pub fn set_window(&self, window: Window) {
        self.shared
            .controls
            .window
            .store(window_bits(window), Ordering::Relaxed);
    }

    /// Sets the gain on the time clocks (see [`Analyzer::set_audio_speed`]).
    pub fn set_audio_speed(&self, gain: f32) {
        self.shared
            .controls
            .audio_speed
            .store(gain.to_bits(), Ordering::Relaxed);
    }

    /// Registers a tap-tempo tap, timed now.
    pub fn tap(&self) {
        let micros = self.shared.controls.epoch.elapsed().as_micros();
        let micros = u64::try_from(micros).unwrap_or(NO_TAP - 1);
        self.shared
            .controls
            .tap_micros
            .store(micros, Ordering::Release);
    }

    /// Registers a tap-tempo tap that happened at `at`, for a tap timed
    /// elsewhere (a phone's, placed on this clock): an instant before the
    /// capture began counts as its start.
    pub fn tap_at(&self, at: std::time::Instant) {
        let micros = at
            .saturating_duration_since(self.shared.controls.epoch)
            .as_micros();
        let micros = u64::try_from(micros).unwrap_or(NO_TAP - 1);
        self.shared
            .controls
            .tap_micros
            .store(micros, Ordering::Release);
    }

    /// Moves the tempo by `delta` BPM and holds it.
    pub fn nudge_bpm(&self, delta: f32) {
        if delta.is_finite() {
            let centi = (delta * 100.0).round() as i32;
            // A saturating add: a wrapping one turns two huge nudges into a
            // small or reversed one.
            let _ = self.shared.controls.nudge_centi.fetch_update(
                Ordering::AcqRel,
                Ordering::Acquire,
                |pending| Some(pending.saturating_add(centi)),
            );
        }
    }

    /// Holds the tempo at an outside clock's (MIDI clock, P-20), or with
    /// `None` hands it back to the estimator.
    pub fn set_external_bpm(&self, bpm: Option<f32>) {
        let centi = bpm
            .filter(|bpm| bpm.is_finite() && *bpm > 0.0)
            .map_or(0, |bpm| (bpm * 100.0).round() as u32);
        let before = self
            .shared
            .controls
            .external_centi
            .swap(centi, Ordering::AcqRel);
        if centi == 0 && before != 0 {
            self.clear_manual_tempo();
        }
    }

    /// Holds the tempo at the one the operator set, or with `None` stops
    /// holding it (D1364). The last tempo then stays until a tap or
    /// [`Self::clear_manual_tempo`], so a tap can take over from it.
    pub fn set_held_bpm(&self, bpm: Option<f32>) {
        let centi = bpm
            .filter(|bpm| bpm.is_finite() && *bpm > 0.0)
            .map_or(0, |bpm| (bpm * 100.0).round() as u32);
        self.shared
            .controls
            .held_centi
            .store(centi, Ordering::Release);
    }

    /// The tempo held for the operator, if one is.
    pub fn held_bpm(&self) -> Option<f32> {
        let centi = self.shared.controls.held_centi.load(Ordering::Acquire);
        (centi != 0).then_some(centi as f32 / 100.0)
    }

    /// Whether a tapped tempo is rounded to a whole BPM (D1364).
    pub fn set_round_taps(&self, round: bool) {
        self.shared
            .controls
            .round_taps
            .store(round, Ordering::Relaxed);
    }

    /// Puts the beat grid at `beat_in_bar` (0 to 4) of the nearest bar, for
    /// an outside clock's Start or Song Position (P-20), or the operator's
    /// beat one (D1364).
    pub fn sync_beat_in_bar(&self, beat_in_bar: f32) {
        if beat_in_bar.is_finite() {
            let milli = (beat_in_bar.rem_euclid(4.0) * 1000.0).round() as u32;
            self.shared
                .controls
                .sync_milli
                .store(milli, Ordering::Release);
        }
    }

    /// Says where in the bar (0 to 4) an outside clock is now, for the
    /// playlist clock's grid to stay on (D1155). Called once a frame.
    pub fn follow_beat_in_bar(&self, beat_in_bar: f32) {
        if beat_in_bar.is_finite() {
            let milli = (beat_in_bar.rem_euclid(4.0) * 1000.0).round() as u32;
            self.shared
                .controls
                .follow_milli
                .store(milli, Ordering::Release);
        }
    }

    /// The octave of the tempo preferred, as last set.
    pub fn tempo_reading(&self) -> TempoReading {
        TempoReading::from_bits(self.shared.controls.tempo_reading.load(Ordering::Relaxed))
    }

    /// Chooses which octave of the tempo to prefer (P-25).
    pub fn set_tempo_reading(&self, reading: TempoReading) {
        self.shared
            .controls
            .tempo_reading
            .store(reading.to_bits(), Ordering::Relaxed);
    }

    /// Hands the tempo back to the automatic estimator.
    pub fn clear_manual_tempo(&self) {
        self.shared
            .controls
            .clear_manual
            .store(true, Ordering::Release);
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            // Waits for the worker to stop; a panic in it already aborted the
            // process in release builds.
            let _ = thread.join();
        }
    }
}

impl std::fmt::Debug for Capture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Capture")
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    /// Whether this machine has any input device at all.
    fn has_input() -> bool {
        list_devices()
            .map(|devices| devices.iter().any(|d| d.kind == DeviceKind::Input))
            .unwrap_or(false)
    }

    #[test]
    fn listing_devices_never_panics_and_degrades_to_empty() -> Result<()> {
        // In a container this is empty or an error; on a desktop it lists
        // real devices. Either is fine; a panic is not.
        match list_devices() {
            Ok(devices) => {
                for device in &devices {
                    assert!(!device.id.is_empty(), "every device has an id");
                }
            }
            Err(error) => assert!(
                !error.to_string().is_empty(),
                "an enumeration error explains itself"
            ),
        }
        Ok(())
    }

    #[test]
    fn start_reports_a_missing_device_as_an_error() -> Result<()> {
        if has_input() {
            // A real device exists; the failure path is exercised below
            // with a device id that cannot exist.
            return Ok(());
        }
        match Capture::start(CaptureConfig::default()) {
            Err(error) => assert!(
                !error.to_string().is_empty(),
                "the error should say what is missing"
            ),
            Ok(_) => return Err(anyhow!("capture started with no input device")),
        }
        Ok(())
    }

    #[test]
    fn an_unknown_device_id_is_an_error_not_a_panic() -> Result<()> {
        let config = CaptureConfig {
            device: DeviceChoice::ById("no-such-device".to_owned()),
            layout: Layout::default(),
        };
        match Capture::start(config) {
            Err(error) => assert!(
                !error.to_string().is_empty(),
                "the error should name the bad device"
            ),
            Ok(_) => return Err(anyhow!("a bogus device id opened")),
        }
        Ok(())
    }

    #[test]
    fn resilient_start_serves_silence_without_a_device() -> Result<()> {
        let config = CaptureConfig {
            device: DeviceChoice::ById("no-such-device".to_owned()),
            layout: Layout::default(),
        };
        let capture = Capture::start_resilient(config)?;
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < until
            && (capture.state() != CaptureState::SilentFallback
                || capture.status().last_error.is_none())
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            capture.state(),
            CaptureState::SilentFallback,
            "no device means the silent fallback"
        );
        let frame = capture.latest();
        assert_eq!(
            frame.scalar("syn_BPM"),
            Some(120.0),
            "the fallback frame is a silent frame"
        );
        assert!(
            capture.status().last_error.is_some(),
            "the status explains why there is no device"
        );

        // Controls are accepted while in fallback.
        capture.set_reactivity(1.5);
        capture.set_audio_speed(0.5);
        capture.tap();
        capture.nudge_bpm(2.0);
        capture.clear_manual_tempo();
        capture.set_external_bpm(Some(128.0));
        capture.set_external_bpm(None);
        capture.sync_beat_in_bar(0.0);
        capture.select_device(DeviceChoice::ById("still-no-such-device".to_owned()));
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < until
            && (capture.state() != CaptureState::SilentFallback
                || capture.status().last_error.is_none())
        {
            std::thread::sleep(Duration::from_millis(5));
        }

        let mut copy = AudioFrame::silent(Layout::default());
        capture.snapshot_into(&mut copy);
        assert_eq!(
            copy.scalars.len(),
            strobe_scene::audio::SCALARS.len(),
            "snapshot_into fills a frame"
        );
        Ok(())
    }

    #[test]
    fn a_held_tempo_holds_until_it_is_let_go_and_a_clock_outranks_it() {
        let controls = Controls::new();
        let mut analyzer = Analyzer::new(48_000);
        controls.held_centi.store(17_400, Ordering::Release);
        controls.apply(&mut analyzer);
        assert!(analyzer.manual_tempo(), "the operator's tempo is in force");
        // Let go for a tap: the tempo stays until the tap says otherwise.
        controls.held_centi.store(0, Ordering::Release);
        controls.apply(&mut analyzer);
        assert!(analyzer.manual_tempo(), "letting go alone changes nothing");
        controls.clear_manual.store(true, Ordering::Release);
        controls.apply(&mut analyzer);
        assert!(!analyzer.manual_tempo(), "Auto hears the music again");
        // Cleared and held in one pass: the hold is the later wish.
        controls.held_centi.store(12_800, Ordering::Release);
        controls.clear_manual.store(true, Ordering::Release);
        controls.apply(&mut analyzer);
        assert!(analyzer.manual_tempo(), "held after the clear");
    }

    #[test]
    fn huge_nudges_saturate_instead_of_wrapping() -> Result<()> {
        let capture = Capture::start_resilient(CaptureConfig {
            device: DeviceChoice::ById("no-such-device".to_owned()),
            layout: Layout::default(),
        })?;
        // Stop the worker consuming the accumulator while it is checked.
        capture.shared.stop.store(true, Ordering::Release);
        if let Some(thread) = capture.thread.as_ref() {
            while !thread.is_finished() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        capture
            .shared
            .controls
            .nudge_centi
            .store(0, Ordering::Release);
        capture.nudge_bpm(1.0e9);
        capture.nudge_bpm(1.0e9);
        let pending = capture.shared.controls.nudge_centi.load(Ordering::Acquire);
        assert!(
            pending > 0,
            "two large upward nudges stay upward, got {pending}"
        );
        Ok(())
    }

    #[test]
    fn dropping_the_handle_stops_the_thread() -> Result<()> {
        let capture = Capture::start_resilient(CaptureConfig {
            device: DeviceChoice::ById("x".to_owned()),
            layout: Layout::default(),
        })?;
        let started = Instant::now();
        drop(capture);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "drop joins the worker promptly"
        );
        Ok(())
    }

    #[test]
    fn state_round_trips_through_its_encoding() -> Result<()> {
        for state in [
            CaptureState::Running,
            CaptureState::Recovering,
            CaptureState::SilentFallback,
        ] {
            assert_eq!(
                CaptureState::from_u8(state.to_u8()),
                state,
                "{state:?} survives the atomic encoding"
            );
        }
        Ok(())
    }
}

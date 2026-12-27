// ============================================================================
// Module:       strobe_audio::capture::device
// Description:  Audio device enumeration and the cpal input stream: opening
//               a device, downmixing to mono, and feeding the ring buffer.
//
// Dependencies: cpal, rtrb, log; crate::capture::CaptureError
// ============================================================================

//! Devices and streams.
//!
//! **What can be captured.** Every input device is a candidate. On Windows
//! an *output* device can be captured too: cpal's WASAPI backend turns on
//! loopback when an input stream is built on a render device, which is how
//! "whatever the speakers are playing" is analysed without a virtual cable.
//! On Linux the PulseAudio or PipeWire server gives the same, and single
//! applications too (`capture::pulse`, D1363); cpal lists ALSA's inputs only.
//!
//! **Linux sound servers.** cpal opens ALSA's `default` PCM, which does not
//! exist under WSLg (only `pulse` does). When the default input will not
//! open, [`open`] tries an input named `pulse`, then `pipewire`, and logs
//! which one it used, before the caller falls back to synthetic audio.
//!
//! **Not every stream error is a failure.** cpal reports a buffer glitch
//! (`Xrun`), a default-device reroute it already followed (`DeviceChanged`)
//! and a refused real-time promotion (`RealtimeDenied`) through the same
//! error callback as a lost device, but the stream keeps running after all
//! three. Those are counted ([`Opened::glitches`]); only the rest mark the
//! stream failed ([`is_fatal`]). Treating a WASAPI glitch as a failure made
//! the worker reopen a working microphone 70 times a second on an AMD
//! desktop (DESKTOP-30KSOCM, Task A1, D266).
//!
//! **The audio callback is a transport stage.** It converts to `f32`,
//! averages the channels into mono, and pushes into a lock-free ring. It
//! does no analysis, takes no lock and allocates nothing; if the analysis
//! thread falls behind, samples are dropped rather than waited for.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{DeviceId, ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig};
use rtrb::{Consumer, Producer, RingBuffer};

use super::CaptureError;
use super::tap::{CallbackTap, DeviceTap, Gate, device_tap};

/// Seconds of audio the ring holds. The analysis thread drains it every
/// 10 ms, so a full second absorbs a scheduling stall of a hundred cycles.
const RING_SECONDS: f32 = 1.0;

/// What kind of source a device is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    /// A microphone, line-in, or monitor source.
    Input,
    /// What an output plays, or on Linux one application.
    Loopback,
}

/// One capturable device, for a settings list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Stable identifier; pass it to [`DeviceChoice::ById`]. An
    /// application's is its name, so it outlasts the streams it plays.
    pub id: String,
    /// Name to show a person.
    pub name: String,
    /// Input or loopback.
    pub kind: DeviceKind,
    /// Whether the system default for its direction.
    pub is_default: bool,
}

/// Which device to capture.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DeviceChoice {
    /// The system default input device.
    #[default]
    DefaultInput,
    /// The system default output device, captured by loopback.
    DefaultLoopback,
    /// A specific device from [`list_devices`].
    ById(String),
}

/// Which of a device's channels feed the analyser (P-22, D914). Averaging
/// every channel dilutes the programme on inputs 1-2 of an eight-channel
/// interface fourfold, and an inverted pair cancels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChannelPick {
    /// The average of every channel.
    #[default]
    All,
    /// One channel, counted from 0.
    One(u8),
    /// The average of this channel and the next, counted from 0.
    Pair(u8),
}

impl ChannelPick {
    /// The choice as saved in the settings: `all`, `3` (one channel, from
    /// 1) or `1-2` (a pair, from 1).
    pub fn key(self) -> String {
        match self {
            Self::All => "all".to_string(),
            Self::One(n) => (u16::from(n) + 1).to_string(),
            Self::Pair(n) => format!("{}-{}", u16::from(n) + 1, u16::from(n) + 2),
        }
    }

    /// The inverse of [`Self::key`]; anything unreadable is `None`.
    pub fn from_key(key: &str) -> Option<Self> {
        let key = key.trim();
        if key == "all" {
            return Some(Self::All);
        }
        if let Some((first, second)) = key.split_once('-') {
            let first: u8 = first.trim().parse().ok()?;
            let second: u8 = second.trim().parse().ok()?;
            return (first >= 1 && second == first.checked_add(1)?).then(|| Self::Pair(first - 1));
        }
        let channel: u8 = key.parse().ok()?;
        channel.checked_sub(1).map(Self::One)
    }

    /// The choice as a number for an atomic.
    pub(crate) fn to_bits(self) -> u32 {
        match self {
            Self::All => 0,
            Self::One(n) => 0x100 | u32::from(n),
            Self::Pair(n) => 0x200 | u32::from(n),
        }
    }

    /// The inverse of [`Self::to_bits`]; anything unknown is `All`.
    pub(crate) fn from_bits(bits: u32) -> Self {
        let n = (bits & 0xFF) as u8;
        match bits & !0xFF {
            0x100 => Self::One(n),
            0x200 => Self::Pair(n),
            _ => Self::All,
        }
    }
}

/// One frame of interleaved samples as a mono sample. A choice past the
/// device's last channel uses the last one.
pub(crate) fn mix_frame<T: Copy>(
    frame: &[T],
    pick: ChannelPick,
    convert: impl Fn(T) -> f32,
) -> f32 {
    let last = frame.len().saturating_sub(1);
    let at = |n: usize| frame.get(n.min(last)).map_or(0.0, |s| convert(*s));
    match pick {
        ChannelPick::All => {
            let sum: f32 = frame.iter().map(|s| convert(*s)).sum();
            sum / frame.len().max(1) as f32
        }
        ChannelPick::One(n) => at(usize::from(n)),
        ChannelPick::Pair(n) => {
            let first = usize::from(n);
            0.5 * (at(first) + at(first + 1))
        }
    }
}

/// A device name for display, tolerating backends that cannot give one.
fn display_name(device: &cpal::Device) -> String {
    device
        .description()
        .map_or_else(|_| "unnamed device".to_owned(), |d| d.name().to_owned())
}

/// A device's stable identifier as a string.
fn device_id(device: &cpal::Device) -> Option<String> {
    device.id().ok().map(|id| id.to_string())
}

/// Every device that can be captured now.
///
/// Returns an empty list on a machine with no audio devices, and an error
/// only when the host itself cannot enumerate.
pub fn list_devices() -> Result<Vec<DeviceInfo>, CaptureError> {
    let host = cpal::default_host();
    let default_input = host.default_input_device().and_then(|d| device_id(&d));
    let default_output = host.default_output_device().and_then(|d| device_id(&d));
    let mut found = Vec::new();

    // What the computer plays, from the sound server; without one, inputs are
    // all there is.
    #[cfg(target_os = "linux")]
    let played = super::pulse::list().unwrap_or_else(|error| {
        log::debug!("no outputs or applications to list: {error}");
        Vec::new()
    });
    let inputs = match host.input_devices() {
        Ok(inputs) => inputs,
        #[cfg(target_os = "linux")]
        Err(error) if !played.is_empty() => {
            log::warn!("the audio inputs cannot be listed: {error}");
            return Ok(played);
        }
        Err(error) => return Err(CaptureError::Host(error.to_string())),
    };
    for device in inputs {
        let Some(id) = device_id(&device) else {
            continue;
        };
        found.push(DeviceInfo {
            is_default: default_input.as_deref() == Some(id.as_str()),
            name: display_name(&device),
            kind: DeviceKind::Input,
            id,
        });
    }

    if cfg!(windows) {
        let outputs = host
            .output_devices()
            .map_err(|e| CaptureError::Host(e.to_string()))?;
        for device in outputs {
            let Some(id) = device_id(&device) else {
                continue;
            };
            found.push(DeviceInfo {
                is_default: default_output.as_deref() == Some(id.as_str()),
                name: format!("{} (loopback)", display_name(&device)),
                kind: DeviceKind::Loopback,
                id,
            });
        }
    }
    #[cfg(target_os = "linux")]
    found.extend(played);
    Ok(found)
}

/// An open, playing capture stream and the consumer end of its ring.
pub(crate) struct Opened {
    /// The CPAL stream; `None` for sound-server streams and test devices.
    pub(crate) _stream: Option<cpal::Stream>,
    /// A Linux sound-server capture thread, when used.
    #[cfg(target_os = "linux")]
    pub(crate) _pulse: Option<super::pulse::PulseThread>,
    /// Mono samples from the audio callback.
    pub(crate) consumer: Consumer<f32>,
    /// Set by the stream's error callback when the device fails.
    pub(crate) failed: Arc<AtomicBool>,
    /// Errors the stream survives (glitches, a followed reroute), counted
    /// by the error callback; the worker reads and resets it.
    pub(crate) glitches: Arc<AtomicU64>,
    /// The device's sample rate.
    pub(crate) sample_rate: u32,
    /// The device's display name.
    pub(crate) name: String,
    /// Whether this is an output device captured by loopback, which
    /// delivers nothing at all while nothing plays, so the stall watchdog
    /// leaves it alone (D420).
    pub(crate) loopback: bool,
    /// The device's samples for a sender that carries the sound (D1100);
    /// `None` for the injected devices of the loss tests.
    pub(crate) tap: Option<DeviceTap>,
}

/// Finds the device `choice` names.
fn find_device(host: &cpal::Host, choice: &DeviceChoice) -> Result<cpal::Device, CaptureError> {
    match choice {
        DeviceChoice::DefaultInput => host.default_input_device().ok_or(CaptureError::NoDevice),
        DeviceChoice::DefaultLoopback => host.default_output_device().ok_or(CaptureError::NoDevice),
        DeviceChoice::ById(text) => {
            let id: DeviceId = text
                .parse()
                .map_err(|_| CaptureError::DeviceNotFound(text.clone()))?;
            host.device_by_id(&id)
                .ok_or_else(|| CaptureError::DeviceNotFound(text.clone()))
        }
    }
}

/// Whether a stream error means the stream has stopped. A glitch, a
/// reroute cpal already followed, and a refused real-time promotion leave
/// it running; anything else, including kinds cpal adds later, is treated
/// as fatal so the device is reopened.
pub(crate) fn is_fatal(kind: ErrorKind) -> bool {
    !matches!(
        kind,
        ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied
    )
}

/// The flags the stream's error callback writes.
#[derive(Clone)]
struct Health {
    failed: Arc<AtomicBool>,
    glitches: Arc<AtomicU64>,
}

/// Builds the input stream for one sample type.
fn build<T>(
    device: &cpal::Device,
    config: StreamConfig,
    mut producer: Producer<f32>,
    health: Health,
    pick: Arc<AtomicU32>,
    mut tap: CallbackTap,
) -> Result<cpal::Stream, CaptureError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels.max(1));
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                // One atomic load when no sender wants the sound (D1100).
                tap.push(data, |s| s.to_sample::<f32>());
                let pick = ChannelPick::from_bits(pick.load(Ordering::Relaxed));
                for frame in data.chunks(channels) {
                    let mono = mix_frame(frame, pick, |s| s.to_sample::<f32>());
                    // A full ring means the analysis thread is behind: drop
                    // the sample. Blocking here would stall the driver.
                    let _ = producer.push(mono);
                }
            },
            move |error| {
                if is_fatal(error.kind()) {
                    log::warn!("audio stream error: {error}");
                    health.failed.store(true, Ordering::Release);
                } else {
                    health.glitches.fetch_add(1, Ordering::Relaxed);
                }
            },
            None,
        )
        .map_err(|e| CaptureError::Stream(e.to_string()))
}

/// The sound-server PCMs tried, in order, when the default input will not
/// open on Linux. WSLg has no ALSA `default` PCM but does have `pulse`.
const FALLBACK_NAMES: [&str; 2] = ["pulse", "pipewire"];

/// Which of `names` to use when the default input cannot be opened: the
/// first match for [`FALLBACK_NAMES`], in that order, ignoring case.
fn fallback_index(names: &[String]) -> Option<usize> {
    FALLBACK_NAMES.iter().find_map(|wanted| {
        names
            .iter()
            .position(|name| name.trim().eq_ignore_ascii_case(wanted))
    })
}

/// A device's name for [`fallback_index`]: the backend's own id (ALSA's PCM
/// name, `pulse`) when there is one, else the display name.
fn fallback_name(device: &cpal::Device) -> String {
    device
        .id()
        .map_or_else(|_| display_name(device), |id| id.id().to_owned())
}

/// Opens the input device named `pulse`, else `pipewire`, among the host's
/// inputs. `first` is the error that sent us here, returned if neither opens.
fn open_sound_server(
    host: &cpal::Host,
    first: CaptureError,
    pick: &Arc<AtomicU32>,
    gate: &Arc<Gate>,
) -> Result<Opened, CaptureError> {
    let Ok(inputs) = host.input_devices() else {
        return Err(first);
    };
    let devices: Vec<cpal::Device> = inputs.collect();
    let names: Vec<String> = devices.iter().map(fallback_name).collect();
    let Some(device) = fallback_index(&names).and_then(|i| devices.get(i)) else {
        return Err(first);
    };
    match open_device(device, pick, gate) {
        Ok(opened) => {
            log::info!(
                "default input unavailable ({first}); using the {} device",
                fallback_name(device)
            );
            Ok(opened)
        }
        Err(error) => {
            log::warn!("fallback input {} failed: {error}", fallback_name(device));
            Err(first)
        }
    }
}

/// Opens `choice` and starts it playing. On Linux a default input that will
/// not open falls back to a `pulse` or `pipewire` device (see
/// [`open_sound_server`]).
pub(crate) fn open(
    choice: &DeviceChoice,
    pick: &Arc<AtomicU32>,
    gate: &Arc<Gate>,
) -> Result<Opened, CaptureError> {
    #[cfg(target_os = "linux")]
    if super::pulse::handles(choice) {
        return super::pulse::open(choice, pick, gate);
    }
    let host = cpal::default_host();
    let first = match find_device(&host, choice).and_then(|device| open_device(&device, pick, gate))
    {
        Ok(opened) => return Ok(opened),
        Err(error) => error,
    };
    if cfg!(target_os = "linux") && *choice == DeviceChoice::DefaultInput {
        return open_sound_server(&host, first, pick, gate);
    }
    Err(first)
}

/// How much a sample format is preferred, `None` when [`open_device`] cannot
/// read it. Lower is better: `f32` needs no conversion.
fn format_rank(format: SampleFormat) -> Option<u8> {
    const READABLE: [SampleFormat; 8] = [
        SampleFormat::F32,
        SampleFormat::I16,
        SampleFormat::I24,
        SampleFormat::I32,
        SampleFormat::F64,
        SampleFormat::U16,
        SampleFormat::I8,
        SampleFormat::U8,
    ];
    READABLE
        .iter()
        .position(|f| *f == format)
        .and_then(|rank| u8::try_from(rank).ok())
}

/// The best of `formats` this code can read: the index of the lowest
/// [`format_rank`].
fn best_format(formats: &[SampleFormat]) -> Option<usize> {
    formats
        .iter()
        .enumerate()
        .filter_map(|(i, f)| format_rank(*f).map(|rank| (rank, i)))
        .min()
        .map(|(_, i)| i)
}

/// When the device's default format is one we cannot read (a 24-bit or
/// 8-bit device), another of its input configurations that we can (P-18,
/// D913), at the default's rate where it allows.
fn alternative_config(
    device: &cpal::Device,
    default: &cpal::SupportedStreamConfig,
) -> Option<cpal::SupportedStreamConfig> {
    let ranges: Vec<_> = device.supported_input_configs().ok()?.collect();
    let formats: Vec<SampleFormat> = ranges.iter().map(|r| r.sample_format()).collect();
    // Prefer a readable format at the default's rate and channel count.
    let same_shape: Vec<usize> = (0..ranges.len())
        .filter(|&i| {
            ranges.get(i).is_some_and(|r| {
                r.channels() == default.channels()
                    && r.try_with_sample_rate(default.sample_rate()).is_some()
            })
        })
        .collect();
    let pool: Vec<SampleFormat> = same_shape
        .iter()
        .filter_map(|&i| formats.get(i).copied())
        .collect();
    let chosen = match best_format(&pool).and_then(|i| same_shape.get(i)) {
        Some(&i) => ranges.get(i)?.try_with_sample_rate(default.sample_rate()),
        None => best_format(&formats)
            .and_then(|i| ranges.get(i))
            .map(|r| r.with_max_sample_rate()),
    }?;
    log::info!(
        "audio input: default format {:?} is not readable; using {:?}",
        default.sample_format(),
        chosen.sample_format()
    );
    Some(chosen)
}

/// Opens one device and starts it playing.
fn open_device(
    device: &cpal::Device,
    pick: &Arc<AtomicU32>,
    gate: &Arc<Gate>,
) -> Result<Opened, CaptureError> {
    let name = display_name(device);

    // A render device has no input configs; its output config describes the
    // loopback format.
    let loopback = !device.supports_input();
    let supported = if !loopback {
        device.default_input_config()
    } else {
        device.default_output_config()
    }
    .map_err(|e| CaptureError::Stream(e.to_string()))?;
    let supported = if loopback || format_rank(supported.sample_format()).is_some() {
        supported
    } else {
        alternative_config(device, &supported).unwrap_or(supported)
    };

    let config = supported.config();
    let sample_rate = config.sample_rate;
    let capacity = ((sample_rate as f32 * RING_SECONDS) as usize).max(1024);
    let (producer, consumer) = RingBuffer::<f32>::new(capacity);
    let (callback_tap, device_side) = device_tap(gate, config.channels, sample_rate);
    let health = Health {
        failed: Arc::new(AtomicBool::new(false)),
        glitches: Arc::new(AtomicU64::new(0)),
    };

    let format = supported.sample_format();
    let stream = if format == SampleFormat::F32 {
        build::<f32>(
            device,
            config,
            producer,
            health.clone(),
            Arc::clone(pick),
            callback_tap,
        )?
    } else if format == SampleFormat::F64 {
        build::<f64>(
            device,
            config,
            producer,
            health.clone(),
            Arc::clone(pick),
            callback_tap,
        )?
    } else if format == SampleFormat::I16 {
        build::<i16>(
            device,
            config,
            producer,
            health.clone(),
            Arc::clone(pick),
            callback_tap,
        )?
    } else if format == SampleFormat::I32 {
        build::<i32>(
            device,
            config,
            producer,
            health.clone(),
            Arc::clone(pick),
            callback_tap,
        )?
    } else if format == SampleFormat::U16 {
        build::<u16>(
            device,
            config,
            producer,
            health.clone(),
            Arc::clone(pick),
            callback_tap,
        )?
    } else if format == SampleFormat::I24 {
        build::<cpal::I24>(
            device,
            config,
            producer,
            health.clone(),
            Arc::clone(pick),
            callback_tap,
        )?
    } else if format == SampleFormat::I8 {
        build::<i8>(
            device,
            config,
            producer,
            health.clone(),
            Arc::clone(pick),
            callback_tap,
        )?
    } else if format == SampleFormat::U8 {
        build::<u8>(
            device,
            config,
            producer,
            health.clone(),
            Arc::clone(pick),
            callback_tap,
        )?
    } else {
        return Err(CaptureError::UnsupportedFormat(format!("{format:?}")));
    };
    stream
        .play()
        .map_err(|e| CaptureError::Stream(e.to_string()))?;
    Ok(Opened {
        _stream: Some(stream),
        #[cfg(target_os = "linux")]
        _pulse: None,
        consumer,
        failed: health.failed,
        glitches: health.glitches,
        sample_rate,
        name,
        loopback,
        tap: Some(device_side),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_fallback_prefers_pulse_then_pipewire() -> Result<()> {
        assert!(
            fallback_index(&names(&["hw:0,0", "pipewire", "Pulse"])) == Some(2),
            "pulse wins over pipewire whatever the order, ignoring case"
        );
        assert!(
            fallback_index(&names(&["sysdefault", "pipewire"])) == Some(1),
            "pipewire is used when pulse is absent"
        );
        assert!(
            fallback_index(&names(&["hw:0,0", "default", "pulseaudio-monitor"])).is_none(),
            "only exact names match"
        );
        assert!(fallback_index(&[]).is_none(), "no devices, no fallback");
        Ok(())
    }

    #[test]
    fn a_chosen_pair_or_channel_is_read_from_a_six_channel_frame() -> Result<()> {
        let frame = [0.5_f32, 0.3, 0.0, 0.0, 0.0, 0.0];
        let mix = |pick| mix_frame(&frame, pick, |s| s);
        assert!(
            (mix(ChannelPick::All) - 0.8 / 6.0).abs() < 1e-6,
            "all channels dilute the programme"
        );
        assert!(
            (mix(ChannelPick::Pair(0)) - 0.4).abs() < 1e-6,
            "inputs 1-2 read at full strength"
        );
        assert!((mix(ChannelPick::One(1)) - 0.3).abs() < 1e-6, "one channel");
        assert!(
            (mix(ChannelPick::Pair(5)) - 0.0).abs() < 1e-6,
            "a pair past the end uses the last channel"
        );
        for pick in [ChannelPick::All, ChannelPick::One(7), ChannelPick::Pair(3)] {
            assert_eq!(ChannelPick::from_bits(pick.to_bits()), pick, "{pick:?}");
        }
        Ok(())
    }

    #[test]
    fn a_channel_choice_is_saved_as_text_and_read_back() -> Result<()> {
        for pick in [
            ChannelPick::All,
            ChannelPick::One(0),
            ChannelPick::One(7),
            ChannelPick::Pair(0),
            ChannelPick::Pair(6),
        ] {
            assert_eq!(ChannelPick::from_key(&pick.key()), Some(pick), "{pick:?}");
        }
        for nonsense in ["", "0", "2-5", "x", "1-", "300"] {
            assert_eq!(ChannelPick::from_key(nonsense), None, "{nonsense:?}");
        }
        Ok(())
    }

    #[test]
    fn the_format_choice_prefers_f32_and_skips_what_cannot_be_read() -> Result<()> {
        use SampleFormat::{F32, I16, I64, U16, U64};
        assert_eq!(best_format(&[I64, U64]), None, "nothing readable");
        assert_eq!(best_format(&[I64, U16, I16]), Some(2), "i16 beats u16");
        assert_eq!(best_format(&[I16, F32]), Some(1), "f32 beats i16");
        assert_eq!(best_format(&[]), None, "no configurations");
        Ok(())
    }

    #[test]
    fn a_glitch_a_followed_reroute_and_a_refused_priority_are_not_failures() -> Result<()> {
        for kind in [
            ErrorKind::Xrun,
            ErrorKind::DeviceChanged,
            ErrorKind::RealtimeDenied,
        ] {
            assert!(!is_fatal(kind), "{kind:?} leaves the stream running");
        }
        for kind in [
            ErrorKind::DeviceNotAvailable,
            ErrorKind::StreamInvalidated,
            ErrorKind::BackendError,
            ErrorKind::DeviceBusy,
            ErrorKind::Other,
        ] {
            assert!(is_fatal(kind), "{kind:?} stops the stream");
        }
        Ok(())
    }
}

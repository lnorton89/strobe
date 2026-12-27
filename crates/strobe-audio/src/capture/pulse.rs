// ============================================================================
// Module:       strobe_audio::capture::pulse
// Description:  What a Linux computer plays, whole or one application's:
//               capture from a PulseAudio server, or PipeWire's stand-in.
//
// Dependencies: libpulse-binding, rtrb, log; crate::capture
// ============================================================================

//! PulseAudio-compatible monitor capture, PipeWire's pulse server included
//! (D1363).
//!
//! One thread per open capture owns the connection, the record stream and the
//! producer ends of the rings. It ends, and says so through `failed`, when the
//! server ends the stream or when the choice has come to mean another stream:
//! the default output changed, or the application started a new one. The
//! capture worker then opens the choice again, as it does for a lost device.
//!
//! **A capture never moves.** Every stream asks for `DONT_MOVE`. Without it
//! PipeWire answers a closed application, or an unplugged output, by linking
//! the capture to the default input: the show would follow the room's
//! microphone under the application's name (D1203).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use libpulse_binding as pulse;
use pulse::callbacks::ListResult;
use pulse::context::subscribe::InterestMaskSet;
use pulse::context::{Context, FlagSet as ContextFlags, State as ContextState};
use pulse::def::BufferAttr;
use pulse::mainloop::standard::Mainloop;
use pulse::operation::State as OperationState;
use pulse::proplist::properties::APPLICATION_NAME;
use pulse::sample::{Format, Spec};
use pulse::stream::{FlagSet as StreamFlags, PeekResult, State as StreamState, Stream};
use pulse::time::MicroSeconds;
use rtrb::{Producer, RingBuffer};

use super::CaptureError;
use super::device::{ChannelPick, DeviceChoice, DeviceInfo, DeviceKind, Opened, mix_frame};
use super::tap::{CallbackTap, Gate, device_tap};

/// An output's id is this and its monitor source's name.
const OUTPUT_PREFIX: &str = "pulse-monitor:";
/// An application's id is this and the name it gives itself. The picker shows
/// the id of a choice that is not there now, so it is one a person can read.
const APP_PREFIX: &str = "application:";
/// What the server is asked for, whatever the device runs at.
const RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
/// The longest wait for each answer of the server.
const TIMEOUT: Duration = Duration::from_secs(3);
/// The longest a turn of the loop waits for something to happen, and so how
/// long a capture of silence takes to notice that it should stop.
const TURN: MicroSeconds = MicroSeconds(50_000);
/// The least time between two looks at what the choice means now: a volume
/// being faded reports a change at every step.
const RECHECK: Duration = Duration::from_millis(500);

fn error(message: impl ToString) -> CaptureError {
    CaptureError::Stream(message.to_string())
}

/// An output of the server.
#[derive(Clone, Debug)]
struct Sink {
    index: u32,
    name: String,
    monitor: String,
    description: String,
}

/// One stream an application is playing.
#[derive(Clone, Debug)]
struct Playback {
    index: u32,
    sink: u32,
    app: String,
    /// Not paused.
    playing: bool,
}

/// What a choice means at the moment.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    /// The monitor source to record.
    source: String,
    /// The one playback stream to record from it; `None` for the whole mix.
    playback: Option<u32>,
    /// What to call it.
    name: String,
}

/// What the server has, as of one look.
#[derive(Clone, Debug, Default)]
struct Catalog {
    sinks: Vec<Sink>,
    playbacks: Vec<Playback>,
    default: Option<String>,
}

impl Catalog {
    /// The output that plays by default: the one the server names, else the
    /// only one there is.
    fn default_sink(&self) -> Option<&Sink> {
        let named = self.default.as_deref();
        match (
            self.sinks
                .iter()
                .find(|sink| Some(sink.name.as_str()) == named),
            self.sinks.as_slice(),
        ) {
            (Some(sink), _) | (None, [sink]) => Some(sink),
            (None, _) => None,
        }
    }

    /// Every output, then every application that is playing, once each
    /// however many streams it has.
    fn devices(&self) -> Vec<DeviceInfo> {
        let default = self.default_sink().map(|sink| sink.index);
        let mut found: Vec<DeviceInfo> = self
            .sinks
            .iter()
            .map(|sink| DeviceInfo {
                id: format!("{OUTPUT_PREFIX}{}", sink.monitor),
                name: output_name(sink),
                kind: DeviceKind::Loopback,
                is_default: default == Some(sink.index),
            })
            .collect();
        for playback in &self.playbacks {
            let id = format!("{APP_PREFIX}{}", playback.app);
            if self.sink_of(playback).is_some() && !found.iter().any(|device| device.id == id) {
                found.push(DeviceInfo {
                    id,
                    name: app_name(&playback.app),
                    kind: DeviceKind::Loopback,
                    is_default: false,
                });
            }
        }
        found
    }

    fn sink_of(&self, playback: &Playback) -> Option<&Sink> {
        self.sinks.iter().find(|sink| sink.index == playback.sink)
    }

    /// What `choice` means now. An application with several streams is its
    /// playing one: `current`, the one being recorded, for as long as it
    /// plays, else the newest.
    fn target(&self, choice: &DeviceChoice, current: Option<u32>) -> Result<Target, CaptureError> {
        let output = |sink: &Sink| Target {
            source: sink.monitor.clone(),
            playback: None,
            name: output_name(sink),
        };
        let id = match choice {
            DeviceChoice::DefaultInput => return Err(CaptureError::NoDevice),
            DeviceChoice::DefaultLoopback => {
                return self.default_sink().map(output).ok_or_else(|| {
                    if self.sinks.is_empty() {
                        CaptureError::NoDevice
                    } else {
                        error("the sound server has no default output; choose an output by name")
                    }
                });
            }
            DeviceChoice::ById(id) => id,
        };
        let found = if let Some(app) = id.strip_prefix(APP_PREFIX) {
            self.playbacks
                .iter()
                .filter(|playback| playback.app == app)
                .filter_map(|playback| Some((playback, self.sink_of(playback)?)))
                .max_by_key(|(playback, _)| {
                    let kept = current == Some(playback.index);
                    (playback.playing, kept, playback.index)
                })
                .map(|(playback, sink)| Target {
                    source: sink.monitor.clone(),
                    playback: Some(playback.index),
                    name: app_name(app),
                })
        } else {
            let monitor = id.strip_prefix(OUTPUT_PREFIX);
            self.sinks
                .iter()
                .find(|sink| Some(sink.monitor.as_str()) == monitor)
                .map(output)
        };
        found.ok_or_else(|| CaptureError::DeviceNotFound(id.clone()))
    }
}

fn output_name(sink: &Sink) -> String {
    format!("{} (output)", sink.description)
}

fn app_name(app: &str) -> String {
    format!("{app} (application)")
}

/// A connection to the sound server. Its fields drop in this order: the
/// context belongs to the loop.
struct Server {
    context: Context,
    mainloop: Mainloop,
}

impl Server {
    /// Connects to the user's sound server, and starts none if there is none.
    fn connect() -> Result<Self, CaptureError> {
        let mainloop =
            Mainloop::new().ok_or_else(|| error("the PulseAudio client could not start"))?;
        let mut context = Context::new(&mainloop, "Strobe")
            .ok_or_else(|| error("the PulseAudio client could not start"))?;
        context
            .connect(None, ContextFlags::NOAUTOSPAWN, None)
            .map_err(error)?;
        let mut server = Self { context, mainloop };
        server.wait("connecting", |context| match context.get_state() {
            ContextState::Ready => Ok(true),
            ContextState::Failed | ContextState::Terminated => {
                Err(error("no PulseAudio or PipeWire sound server is running"))
            }
            ContextState::Unconnected
            | ContextState::Connecting
            | ContextState::Authorizing
            | ContextState::SettingName => Ok(false),
        })?;
        Ok(server)
    }

    /// Sleeps until the server has something to say, [`TURN`] at most, and
    /// deals with it.
    fn turn(&mut self) -> Result<(), CaptureError> {
        self.mainloop.prepare(Some(TURN)).map_err(error)?;
        self.mainloop.poll().map_err(error)?;
        self.mainloop.dispatch().map_err(error)?;
        Ok(())
    }

    /// Turns the loop until `done`, for [`TIMEOUT`] at most.
    fn wait(
        &mut self,
        doing: &str,
        mut done: impl FnMut(&Context) -> Result<bool, CaptureError>,
    ) -> Result<(), CaptureError> {
        let deadline = Instant::now() + TIMEOUT;
        while !done(&self.context)? {
            if Instant::now() >= deadline {
                return Err(error(format!("the sound server did not answer ({doing})")));
            }
            self.turn()?;
        }
        Ok(())
    }

    fn catalog(&mut self) -> Result<Catalog, CaptureError> {
        let catalog = Rc::new(RefCell::new(Catalog::default()));
        let introspect = self.context.introspect();
        let into = Rc::clone(&catalog);
        let sinks = introspect.get_sink_info_list(move |item| {
            if let ListResult::Item(info) = item
                && let (Some(name), Some(monitor)) = (&info.name, &info.monitor_source_name)
            {
                into.borrow_mut().sinks.push(Sink {
                    index: info.index,
                    name: name.to_string(),
                    monitor: monitor.to_string(),
                    description: info.description.as_ref().unwrap_or(name).to_string(),
                });
            }
        });
        let into = Rc::clone(&catalog);
        let playbacks = introspect.get_sink_input_info_list(move |item| {
            if let ListResult::Item(info) = item {
                let app = info
                    .proplist
                    .get_str(APPLICATION_NAME)
                    .or_else(|| info.name.as_ref().map(ToString::to_string))
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| "Unnamed".to_owned());
                into.borrow_mut().playbacks.push(Playback {
                    index: info.index,
                    sink: info.sink,
                    app,
                    playing: !info.corked,
                });
            }
        });
        let into = Rc::clone(&catalog);
        let default = introspect.get_server_info(move |info| {
            into.borrow_mut().default = info.default_sink_name.as_ref().map(ToString::to_string);
        });
        self.wait("listing outputs", |context| {
            if context.get_state() != ContextState::Ready {
                return Err(error("the sound server closed the connection"));
            }
            Ok(sinks.get_state() != OperationState::Running
                && playbacks.get_state() != OperationState::Running
                && default.get_state() != OperationState::Running)
        })?;
        Ok(catalog.take())
    }

    /// Asks to be told of changes; the flag is set whenever something a
    /// [`Target`] depends on may have changed.
    fn watch(&mut self) -> Rc<Cell<bool>> {
        let changed = Rc::new(Cell::new(false));
        let flag = Rc::clone(&changed);
        self.context
            .set_subscribe_callback(Some(Box::new(move |_, _, _| flag.set(true))));
        // Refused, nothing is followed, and a lost stream is still noticed.
        let _ = self.context.subscribe(
            InterestMaskSet::SINK | InterestMaskSet::SINK_INPUT | InterestMaskSet::SERVER,
            |_| {},
        );
        changed
    }

    /// Starts recording `target`.
    fn record(&mut self, target: &Target) -> Result<Stream, CaptureError> {
        /// 20 ms at a time.
        const FRAGMENT: u32 = RATE / 50 * CHANNELS as u32 * 4;
        let spec = Spec {
            format: Format::F32le,
            channels: CHANNELS as u8,
            rate: RATE,
        };
        let mut stream = Stream::new(&mut self.context, "Strobe capture", &spec, None)
            .ok_or_else(|| error("the sound server refused a capture stream"))?;
        if let Some(playback) = target.playback {
            stream.set_monitor_stream(playback).map_err(error)?;
        }
        let buffer = BufferAttr {
            maxlength: u32::MAX,
            tlength: u32::MAX,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: FRAGMENT,
        };
        stream
            .connect_record(
                Some(&target.source),
                Some(&buffer),
                StreamFlags::ADJUST_LATENCY | StreamFlags::DONT_MOVE,
            )
            .map_err(error)?;
        self.wait("opening the capture", |_| match stream.get_state() {
            StreamState::Ready => Ok(true),
            StreamState::Failed | StreamState::Terminated => {
                Err(error(format!("`{}` could not be captured", target.name)))
            }
            StreamState::Unconnected | StreamState::Creating => Ok(false),
        })?;
        Ok(stream)
    }
}

/// Every output and every playing application.
pub(super) fn list() -> Result<Vec<DeviceInfo>, CaptureError> {
    Ok(Server::connect()?.catalog()?.devices())
}

/// Whether `choice` is the sound server's to open.
pub(super) fn handles(choice: &DeviceChoice) -> bool {
    match choice {
        DeviceChoice::DefaultLoopback => true,
        DeviceChoice::ById(id) => id.starts_with(OUTPUT_PREFIX) || id.starts_with(APP_PREFIX),
        DeviceChoice::DefaultInput => false,
    }
}

/// Where the captured sound goes.
struct Feed {
    producer: Producer<f32>,
    tap: CallbackTap,
    pick: Arc<AtomicU32>,
    glitches: Arc<AtomicU64>,
}

impl Feed {
    /// Takes everything `stream` holds. Allocates nothing.
    fn drain(&mut self, stream: &mut Stream) -> Result<(), CaptureError> {
        /// Samples converted at a time, a whole number of frames.
        const BLOCK: usize = 1024;
        let mut block = [0.0_f32; BLOCK];
        loop {
            match stream.peek().map_err(error)? {
                PeekResult::Empty => return Ok(()),
                // Sound the server lost.
                PeekResult::Hole(_) => {
                    self.glitches.fetch_add(1, Ordering::Relaxed);
                }
                PeekResult::Data(bytes) => {
                    for part in bytes.as_chunks::<4>().0.chunks(BLOCK) {
                        for (sample, raw) in block.iter_mut().zip(part) {
                            *sample = f32::from_le_bytes(*raw);
                        }
                        let (samples, _) = block.split_at(part.len());
                        self.push(samples);
                    }
                }
            }
            stream.discard().map_err(error)?;
        }
    }

    fn push(&mut self, samples: &[f32]) {
        self.tap.push(samples, |sample| sample);
        let pick = ChannelPick::from_bits(self.pick.load(Ordering::Relaxed));
        for frame in samples.chunks_exact(usize::from(CHANNELS)) {
            // A full ring means the analysis thread is behind: drop the
            // sample, as the CPAL callback does.
            let _ = self.producer.push(mix_frame(frame, pick, |sample| sample));
        }
    }
}

/// Captures `choice` until `stop`, or until the stream or what the choice
/// means is lost. `opened` hears once: the name of what was opened. An error
/// before that is the caller's to report.
fn capture(
    choice: &DeviceChoice,
    feed: &mut Feed,
    stop: &AtomicBool,
    opened: &SyncSender<Result<String, CaptureError>>,
) -> Result<(), CaptureError> {
    let mut server = Server::connect()?;
    // Before the first look, so nothing that changes after it is missed.
    let changed = server.watch();
    let target = server.catalog()?.target(choice, None)?;
    let mut stream = server.record(&target)?;
    if opened.send(Ok(target.name.clone())).is_err() {
        return Ok(());
    }
    let mut next_look = Instant::now();
    while !stop.load(Ordering::Acquire) {
        server.turn()?;
        if stream.get_state() != StreamState::Ready
            || server.context.get_state() != ContextState::Ready
        {
            return Err(error(format!("`{}` is gone", target.name)));
        }
        feed.drain(&mut stream)?;
        if changed.get() && Instant::now() >= next_look {
            changed.set(false);
            next_look = Instant::now() + RECHECK;
            let now = server.catalog()?.target(choice, target.playback)?;
            if now != target {
                return Err(error(format!("following it to `{}`", now.name)));
            }
        }
    }
    Ok(())
}

/// The thread of an open capture; dropping it ends the capture.
pub(super) struct PulseThread {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for PulseThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::warn!("the sound server capture thread stopped unexpectedly");
        }
    }
}

/// Opens `choice`, one that [`handles`] claims, and starts it playing.
pub(super) fn open(
    choice: &DeviceChoice,
    pick: &Arc<AtomicU32>,
    gate: &Arc<Gate>,
) -> Result<Opened, CaptureError> {
    // One second, as for a device.
    let (producer, consumer) = RingBuffer::new(RATE as usize);
    let (callback_tap, device_side) = device_tap(gate, CHANNELS, RATE);
    let failed = Arc::new(AtomicBool::new(false));
    let glitches = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let mut feed = Feed {
        producer,
        tap: callback_tap,
        pick: Arc::clone(pick),
        glitches: Arc::clone(&glitches),
    };
    let (opened, answer) = sync_channel(1);
    let thread = thread::Builder::new()
        .name("strobe-pulse".into())
        .spawn({
            let (choice, stop, failed) = (choice.clone(), Arc::clone(&stop), Arc::clone(&failed));
            move || {
                if let Err(reason) = capture(&choice, &mut feed, &stop, &opened) {
                    // Once open, nobody waits for an answer: `failed` is what
                    // the worker looks at, and the log says why.
                    if let Err(unsent) = opened.send(Err(reason))
                        && let Err(reason) = unsent.0
                    {
                        log::info!("sound server capture ended: {reason}");
                    }
                    failed.store(true, Ordering::Release);
                }
            }
        })
        .map_err(|e| CaptureError::Thread(e.to_string()))?;
    let guard = PulseThread {
        stop,
        thread: Some(thread),
    };
    // Every step of the thread up to its answer has a time limit.
    let name = answer
        .recv()
        .map_err(|_| error("the sound server capture thread stopped"))??;
    Ok(Opened {
        _stream: None,
        _pulse: Some(guard),
        consumer,
        failed,
        glitches,
        sample_rate: RATE,
        name,
        loopback: true,
        tap: Some(device_side),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context as _, Result};

    fn sink(index: u32, name: &str) -> Sink {
        Sink {
            index,
            name: name.to_owned(),
            monitor: format!("{name}.monitor"),
            description: name.to_uppercase(),
        }
    }

    fn playback(index: u32, sink: u32, app: &str, playing: bool) -> Playback {
        Playback {
            index,
            sink,
            app: app.to_owned(),
            playing,
        }
    }

    fn by_id(id: &str) -> DeviceChoice {
        DeviceChoice::ById(id.to_owned())
    }

    /// The stream and source `application:Player` means in `catalog`.
    fn player(catalog: &Catalog, current: Option<u32>) -> Result<(Option<u32>, String)> {
        let target = catalog.target(&by_id("application:Player"), current)?;
        Ok((target.playback, target.source))
    }

    #[test]
    fn an_application_is_listed_once_and_found_again_after_it_restarts() -> Result<()> {
        let mut catalog = Catalog {
            sinks: vec![sink(7, "speakers")],
            playbacks: vec![
                playback(42, 7, "Player", true),
                playback(43, 7, "Player", true),
                playback(44, 9, "Nowhere", true),
            ],
            default: Some("speakers".to_owned()),
        };
        let ids: Vec<String> = catalog.devices().into_iter().map(|d| d.id).collect();
        assert_eq!(
            ids,
            ["pulse-monitor:speakers.monitor", "application:Player"],
            "the output, and the application once; not one on an unknown output"
        );
        assert!(
            ids.iter().all(|id| handles(&by_id(id))),
            "everything listed is opened here"
        );
        catalog.playbacks = vec![playback(99, 7, "Player", true)];
        assert_eq!(
            player(&catalog, None)?.0,
            Some(99),
            "the same choice finds the stream it plays after a restart"
        );
        catalog.playbacks = vec![playback(99, 7, "Other", true)];
        assert!(
            matches!(
                catalog.target(&by_id("application:Player"), Some(99)),
                Err(CaptureError::DeviceNotFound(_))
            ),
            "another application is never taken for it"
        );
        Ok(())
    }

    #[test]
    fn an_applications_playing_stream_is_followed() -> Result<()> {
        let mut catalog = Catalog {
            sinks: vec![sink(7, "speakers"), sink(8, "hdmi")],
            playbacks: vec![
                playback(1, 7, "Player", true),
                playback(2, 8, "Player", true),
            ],
            default: None,
        };
        assert_eq!(player(&catalog, None)?.0, Some(2), "the newest at first");
        assert_eq!(
            player(&catalog, Some(1))?.0,
            Some(1),
            "a second stream does not take over from one that is playing"
        );
        for stream in catalog.playbacks.iter_mut().filter(|p| p.index == 1) {
            stream.playing = false;
        }
        assert_eq!(
            player(&catalog, Some(1))?,
            (Some(2), "hdmi.monitor".to_owned()),
            "paused, it gives way to the one that plays, on its own output"
        );
        catalog.playbacks.retain(|p| p.index == 1);
        assert_eq!(
            player(&catalog, Some(1))?.0,
            Some(1),
            "paused with nothing else playing, it is kept"
        );
        Ok(())
    }

    #[test]
    fn the_default_output_is_the_servers_or_the_only_one() -> Result<()> {
        let source = |catalog: &Catalog| {
            catalog
                .target(&DeviceChoice::DefaultLoopback, None)
                .map(|target| target.source)
        };
        let mut catalog = Catalog {
            sinks: vec![sink(7, "speakers")],
            playbacks: Vec::new(),
            default: Some("gone".to_owned()),
        };
        assert_eq!(source(&catalog)?, "speakers.monitor", "the only one");
        catalog.sinks.push(sink(8, "hdmi"));
        let refusal = source(&catalog)
            .err()
            .context("two outputs and no default")?;
        assert!(
            refusal.to_string().contains("choose an output"),
            "none is picked at random, and the message says what to do: {refusal}"
        );
        assert!(
            catalog.devices().iter().all(|device| !device.is_default),
            "and none is marked as the default"
        );
        catalog.default = Some("hdmi".to_owned());
        assert_eq!(source(&catalog)?, "hdmi.monitor", "the one it names");
        catalog.sinks.clear();
        assert!(
            matches!(source(&catalog), Err(CaptureError::NoDevice)),
            "no output, no device"
        );
        Ok(())
    }
}

// ============================================================================
// Module:       strobe_audio::capture::pulse
// Description:  Linux sound-server output and application stream capture.
// Dependencies: libpulse-binding, rtrb; crate::capture
// ============================================================================

//! PulseAudio-compatible monitor capture, including PipeWire's pulse server.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use libpulse_binding as pulse;
use pulse::callbacks::ListResult;
use pulse::context::{Context, FlagSet as ContextFlags, State as ContextState};
use pulse::mainloop::standard::Mainloop;
use pulse::operation::State as OperationState;
use pulse::sample::{Format, Spec};
use pulse::stream::{FlagSet as StreamFlags, PeekResult, State as StreamState, Stream};
use rtrb::RingBuffer;

use super::CaptureError;
use super::device::{ChannelPick, DeviceChoice, DeviceInfo, DeviceKind, Opened, mix_frame};
use super::tap::{Gate, device_tap};

const PREFIX: &str = "pulse-monitor:";
const APP_PREFIX: &str = "pulse-app:";
const RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone)]
struct Sink {
    index: u32,
    name: String,
    monitor: String,
    description: String,
}

struct App {
    index: u32,
    sink: u32,
    name: String,
}

struct Catalog {
    sinks: Vec<Sink>,
    apps: Vec<App>,
    default: Option<String>,
}

fn error(message: impl ToString) -> CaptureError {
    CaptureError::Stream(message.to_string())
}

fn connect() -> Result<(Mainloop, Context), CaptureError> {
    let mut mainloop = Mainloop::new().ok_or_else(|| error("PulseAudio mainloop unavailable"))?;
    let mut context =
        Context::new(&mainloop, "Strobe").ok_or_else(|| error("PulseAudio context unavailable"))?;
    context
        .connect(None, ContextFlags::NOAUTOSPAWN, None)
        .map_err(error)?;
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match context.get_state() {
            ContextState::Ready => return Ok((mainloop, context)),
            ContextState::Failed | ContextState::Terminated => {
                return Err(error("sound server unavailable"));
            }
            ContextState::Unconnected
            | ContextState::Connecting
            | ContextState::Authorizing
            | ContextState::SettingName
                if Instant::now() >= deadline =>
            {
                return Err(error("sound server connection timed out"));
            }
            ContextState::Unconnected
            | ContextState::Connecting
            | ContextState::Authorizing
            | ContextState::SettingName => {
                mainloop.iterate(false);
                thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

fn catalog() -> Result<Catalog, CaptureError> {
    let (mut mainloop, context) = connect()?;
    let sinks = Rc::new(RefCell::new(Vec::new()));
    let apps = Rc::new(RefCell::new(Vec::new()));
    let default = Rc::new(RefCell::new(None));
    let sink_copy = Rc::clone(&sinks);
    let sink_op = context.introspect().get_sink_info_list(move |item| {
        if let ListResult::Item(info) = item
            && let (Some(name), Some(monitor)) = (&info.name, &info.monitor_source_name)
        {
            sink_copy.borrow_mut().push(Sink {
                index: info.index,
                name: name.to_string(),
                monitor: monitor.to_string(),
                description: info.description.as_deref().unwrap_or(name).to_string(),
            });
        }
    });
    let app_copy = Rc::clone(&apps);
    let app_op = context.introspect().get_sink_input_info_list(move |item| {
        if let ListResult::Item(info) = item {
            let name = info
                .proplist
                .get_str(pulse::proplist::properties::APPLICATION_NAME)
                .or_else(|| info.name.as_ref().map(ToString::to_string))
                .unwrap_or_else(|| "Application".to_owned());
            app_copy.borrow_mut().push(App {
                index: info.index,
                sink: info.sink,
                name,
            });
        }
    });
    let default_copy = Rc::clone(&default);
    let default_op = context.introspect().get_server_info(move |info| {
        *default_copy.borrow_mut() = info.default_sink_name.as_ref().map(ToString::to_string);
    });
    let deadline = Instant::now() + TIMEOUT;
    while sink_op.get_state() == OperationState::Running
        || app_op.get_state() == OperationState::Running
        || default_op.get_state() == OperationState::Running
    {
        if Instant::now() >= deadline || context.get_state() != ContextState::Ready {
            return Err(error("sound server enumeration failed"));
        }
        mainloop.iterate(false);
        thread::sleep(Duration::from_millis(2));
    }
    let sinks = std::mem::take(&mut *sinks.borrow_mut());
    let apps = std::mem::take(&mut *apps.borrow_mut());
    let default = default.borrow_mut().take();
    Ok(Catalog {
        sinks,
        apps,
        default,
    })
}

pub(super) fn list() -> Result<Vec<DeviceInfo>, CaptureError> {
    Ok(list_from_catalog(&catalog()?))
}

pub(super) fn handles(choice: &DeviceChoice) -> bool {
    match choice {
        DeviceChoice::DefaultLoopback => true,
        DeviceChoice::ById(id) => id.starts_with(PREFIX) || id.starts_with(APP_PREFIX),
        DeviceChoice::DefaultInput => false,
    }
}

struct Target {
    source: String,
    app: Option<u32>,
    name: String,
}
fn target(choice: &DeviceChoice) -> Result<Target, CaptureError> {
    let catalog = catalog()?;
    let devices = list_from_catalog(&catalog);
    let chosen = match choice {
        DeviceChoice::DefaultLoopback => devices.iter().find(|d| d.is_default),
        DeviceChoice::ById(id) => devices.iter().find(|d| &d.id == id),
        DeviceChoice::DefaultInput => None,
    }
    .ok_or_else(|| match choice {
        DeviceChoice::ById(id) => CaptureError::DeviceNotFound(id.clone()),
        DeviceChoice::DefaultLoopback if !catalog.sinks.is_empty() => {
            error("sound server has no default output; select an output monitor")
        }
        DeviceChoice::DefaultInput | DeviceChoice::DefaultLoopback => CaptureError::NoDevice,
    })?;
    let (source, app) = if let Some(source) = chosen.id.strip_prefix(PREFIX) {
        (source.to_owned(), None)
    } else {
        let rest = chosen
            .id
            .strip_prefix(APP_PREFIX)
            .ok_or(CaptureError::NoDevice)?;
        let (index, rest) = rest.split_once(':').ok_or(CaptureError::NoDevice)?;
        let (_, source) = rest.split_once(':').ok_or(CaptureError::NoDevice)?;
        (source.to_owned(), Some(index.parse().map_err(error)?))
    };
    Ok(Target {
        source,
        app,
        name: chosen.name.clone(),
    })
}
fn list_from_catalog(c: &Catalog) -> Vec<DeviceInfo> {
    let mut out: Vec<_> = c
        .sinks
        .iter()
        .map(|s| DeviceInfo {
            id: format!("{PREFIX}{}", s.monitor),
            name: format!("{} (output monitor)", s.description),
            kind: DeviceKind::Loopback,
            is_default: match c
                .default
                .as_deref()
                .and_then(|name| c.sinks.iter().find(|sink| sink.name == name))
                .or_else(|| (c.sinks.len() == 1).then(|| &c.sinks[0]))
            {
                Some(default) => default.index == s.index,
                None => false,
            },
        })
        .collect();
    for app in &c.apps {
        if let Some(s) = c.sinks.iter().find(|s| s.index == app.sink) {
            out.push(DeviceInfo {
                id: format!(
                    "{APP_PREFIX}{}:{}:{}",
                    app.index,
                    app.name
                        .as_bytes()
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>(),
                    s.monitor
                ),
                name: format!("{} (application)", app.name),
                kind: DeviceKind::Loopback,
                is_default: false,
            });
        }
    }
    out
}

pub(super) struct PulseThread {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}
impl Drop for PulseThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take()
            && t.join().is_err()
        {
            log::warn!("sound server capture thread stopped unexpectedly");
        }
    }
}

pub(super) fn open(
    choice: &DeviceChoice,
    pick: &Arc<AtomicU32>,
    gate: &Arc<Gate>,
) -> Result<Opened, CaptureError> {
    let target = target(choice)?;
    let (mut producer, consumer) = RingBuffer::new(RATE as usize);
    let (mut tap, device_side) = device_tap(gate, CHANNELS, RATE);
    let failed = Arc::new(AtomicBool::new(false));
    let glitches = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::sync_channel(1);
    let worker_stop = Arc::clone(&stop);
    let worker_failed = Arc::clone(&failed);
    let worker_pick = Arc::clone(pick);
    let name = target.name.clone();
    let thread = thread::Builder::new()
        .name("strobe-pulse".into())
        .spawn(move || {
            let mut run = || -> Result<(), CaptureError> {
                let (mut mainloop, mut context) = connect()?;
                let spec = Spec {
                    format: Format::F32le,
                    channels: CHANNELS as u8,
                    rate: RATE,
                };
                let mut stream = Stream::new(&mut context, "Strobe capture", &spec, None)
                    .ok_or_else(|| error("could not create monitor stream"))?;
                if let Some(app) = target.app {
                    stream.set_monitor_stream(app).map_err(error)?;
                }
                let buffer = pulse::def::BufferAttr {
                    maxlength: u32::MAX,
                    tlength: u32::MAX,
                    prebuf: u32::MAX,
                    minreq: u32::MAX,
                    fragsize: RATE * u32::from(CHANNELS) * 4 / 50,
                };
                stream
                    .connect_record(
                        Some(&target.source),
                        Some(&buffer),
                        StreamFlags::ADJUST_LATENCY,
                    )
                    .map_err(error)?;
                let deadline = Instant::now() + TIMEOUT;
                loop {
                    mainloop.iterate(false);
                    match stream.get_state() {
                        StreamState::Ready => break,
                        StreamState::Failed | StreamState::Terminated => {
                            return Err(error("monitor stream could not start"));
                        }
                        StreamState::Unconnected | StreamState::Creating
                            if Instant::now() >= deadline =>
                        {
                            return Err(error("monitor stream timed out"));
                        }
                        StreamState::Unconnected | StreamState::Creating => {
                            thread::sleep(Duration::from_millis(2))
                        }
                    }
                }
                if tx.send(Ok(())).is_err() {
                    return Ok(());
                }
                while !worker_stop.load(Ordering::Acquire) {
                    mainloop.iterate(false);
                    if stream.get_state() != StreamState::Ready
                        || context.get_state() != ContextState::Ready
                    {
                        return Err(error("sound server stream stopped"));
                    }
                    loop {
                        match stream.peek().map_err(error)? {
                            PeekResult::Empty => break,
                            PeekResult::Hole(_) => {}
                            PeekResult::Data(bytes) => {
                                // Convert a single bounded chunk at a time, preserving channel frames.
                                for chunk in bytes.chunks(4096) {
                                    let mut buffer = [0.0_f32; 1024];
                                    let count = chunk.len() / 4;
                                    for (dst, b) in
                                        buffer.iter_mut().zip(chunk.as_chunks::<4>().0.iter())
                                    {
                                        *dst = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                                    }
                                    let samples = &buffer[..count];
                                    tap.push(samples, |s| s);
                                    let choice =
                                        ChannelPick::from_bits(worker_pick.load(Ordering::Relaxed));
                                    for frame in samples.as_chunks::<2>().0.iter() {
                                        // A full ring drops samples rather than blocking capture.
                                        let _ = producer.push(mix_frame(frame, choice, |s| s));
                                    }
                                }
                            }
                        }
                        stream.discard().map_err(error)?;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(())
            };
            if let Err(e) = run() {
                // After opening, the receiver is gone; the worker sees `failed`.
                let _ = tx.send(Err(e));
                worker_failed.store(true, Ordering::Release);
            }
        })
        .map_err(|e| CaptureError::Thread(e.to_string()))?;
    let guard = PulseThread {
        stop,
        thread: Some(thread),
    };
    match rx.recv_timeout(TIMEOUT * 2 + Duration::from_secs(1)) {
        Ok(result) => result?,
        Err(_) => return Err(error("sound server open timed out")),
    }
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

    #[test]
    fn monitor_and_app_choices_follow_their_sinks_and_do_not_reuse_other_app_ids() {
        let mut catalog = Catalog {
            sinks: vec![Sink {
                index: 7,
                name: "speakers".into(),
                monitor: "speakers.monitor".into(),
                description: "Speakers".into(),
            }],
            apps: vec![App {
                index: 42,
                sink: 7,
                name: "Player A".into(),
            }],
            default: Some("missing".into()),
        };
        let devices = list_from_catalog(&catalog);
        assert_eq!(
            devices.len(),
            2,
            "the output and its application are selectable"
        );
        assert!(
            devices[0].is_default,
            "an unavailable default falls back to an available output"
        );
        assert!(
            !devices[1].is_default,
            "application streams are not default outputs"
        );
        assert!(
            handles(&DeviceChoice::ById(devices[1].id.clone())),
            "the application goes to the sound server"
        );
        let before = devices[1].id.clone();
        catalog.apps[0].name = "Player B".into();
        assert_ne!(
            list_from_catalog(&catalog)[1].id,
            before,
            "an index reused by another application must not select it"
        );
        catalog.sinks.push(Sink {
            index: 8,
            name: "headphones".into(),
            monitor: "headphones.monitor".into(),
            description: "Headphones".into(),
        });
        assert!(
            list_from_catalog(&catalog)
                .iter()
                .all(|device| !device.is_default),
            "an unknown default must not choose an arbitrary output"
        );
        let _ = catalog.sinks.pop();
        catalog.apps[0].sink = 8;
        assert_eq!(
            list_from_catalog(&catalog).len(),
            1,
            "a stream without a known monitor is not offered"
        );
    }
}

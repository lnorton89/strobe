// ============================================================================
// Module:       strobe_io::hub
// Description:  The worker threads (MIDI, OSC, gamepads) behind one handle, and the
//               bounded queues they deliver into: one for events in order,
//               one for the latest value of each fader.
//
// Dependencies: std (threads, mpsc, net); crate::{event, config, message,
//               midi, osc, pad_worker}
// ============================================================================

//! The I/O hub (D171).
//!
//! Three worker threads, one per transport, own every blocking call: the
//! MIDI worker enumerates and opens devices, the OSC worker sits in
//! `recv_from`, the gamepad worker waits for a pad to do something (D1320).
//! They never touch app state. They hand the app typed [`Event`]s through
//! two **bounded** queues, and a full one drops the newest message and
//! counts it, because a stalled frame loop must never push back into a
//! driver callback.
//!
//! - **Continuous MIDI values** (a CC, a pitch bend) wait in a table of at
//!   most [`LATEST`] entries holding the **newest value per source** (device,
//!   channel, controller): a fader sweep at 1 kHz, or a controller stuck
//!   sending, while the frame loop is stalled replaces one entry instead of
//!   piling up. A CC that crosses the middle of its range (64) is kept as a
//!   new entry rather than folded into the last one, so a CC button's press
//!   and release (127 then 0) both arrive even if both land within one frame
//!   (D421).
//! - **An endless encoder** is the exception to "newest wins" (D942): its
//!   clicks are changes, so folding one into the last would lose them. A
//!   controller the app has said is an encoder ([`Hub::set_relative`]) has
//!   its control changes decoded here and **summed** into one
//!   [`MidiMessage::ControlDelta`] per source and frame, so ten clicks in
//!   one frame arrive as ten. Channel and key pressure fold like a fader.
//! - **A stick or trigger** waits like a fader, in a table of its own, at
//!   most [`LATEST_AXES`] entries. A push past half way is a new entry, so a
//!   trigger pulled and let go within one frame still presses (D1323).
//! - **Everything else** (notes, pad buttons, program changes, OSC, status reports) keeps
//!   its order in a channel of [`QUEUE`] events. Faders no longer share it,
//!   so a flood of them can never fill it and drop a note off.
//!
//! The app calls [`Hub::drain`] once per scene frame; it takes the ordered
//! events first, then the latest values, at most the number it is told to in
//! all, and never blocks.
//!
//! The app commands the workers through small channels
//! ([`Hub::set_osc`], [`Hub::set_midi`], [`Hub::rescan_midi`]); those calls
//! return at once and the worker acts on its next wake-up (the OSC socket
//! wakes every 50 ms, the MIDI worker immediately).
//!
//! Dropping the hub stops the workers and waits for them, which takes at
//! most one OSC wake-up.

use crate::config::{MidiSettings, OscSettings, PadSettings};
use crate::event::{Event, InputEvent, Status};
use crate::gamepad::{PadAxis, PadMessage};
use crate::mapping::Encoder;
use crate::message::MidiMessage;
use crate::pad_worker::{self, DriverFactory, PadControl};
use crate::{listener, midi};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::thread::JoinHandle;

/// How many ordered events the queue holds before it starts dropping.
pub const QUEUE: usize = 2048;

/// How many continuous MIDI values (each the newest for its source, or for
/// one half of a CC's range) wait at once before new ones are dropped.
pub const LATEST: usize = 1024;

/// How many stick and trigger values wait at once: every axis of five pads,
/// each both sides of half way.
pub const LATEST_AXES: usize = 64;

/// A source of continuous MIDI values on one device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Continuous {
    /// A CC: its channel and controller.
    Control(u8, u8),
    /// The pitch wheel on a channel.
    Bend(u8),
    /// Channel pressure on a channel.
    Pressure(u8),
    /// Pressure on one note of a channel.
    KeyPressure(u8, u8),
}

/// A controller the app maps as an endless encoder (D942).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelativeCc {
    /// The device, or any device.
    pub device: Option<String>,
    /// Channel, `1..=16`, as a mapping's source has it.
    pub channel: u8,
    /// Controller number.
    pub controller: u8,
    /// How it says left and right.
    pub encoder: Encoder,
}

impl RelativeCc {
    /// The clicks `message` on `device` is, if this entry says it is an
    /// encoder's.
    fn clicks(&self, device: &str, message: &MidiMessage) -> Option<(u8, u8, i16)> {
        let MidiMessage::ControlChange {
            channel,
            controller,
            value,
        } = *message
        else {
            return None;
        };
        let same = self.channel == channel + 1
            && self.controller == controller
            && self.device.as_deref().is_none_or(|d| d == device);
        same.then(|| (channel, controller, self.encoder.decode(value)))
    }
}

impl Continuous {
    /// The source `message` is a value of, and whether the value is in the
    /// top half of a CC's range; `None` for a discrete message, which is
    /// never folded into another.
    fn of(message: &MidiMessage) -> Option<(Self, bool)> {
        match *message {
            MidiMessage::ControlChange {
                channel,
                controller,
                value,
            } => Some((Self::Control(channel, controller), value >= 64)),
            MidiMessage::PitchBend { channel, .. } => Some((Self::Bend(channel), false)),
            MidiMessage::ChannelPressure { channel, .. } => Some((Self::Pressure(channel), false)),
            MidiMessage::KeyPressure { channel, note, .. } => {
                Some((Self::KeyPressure(channel, note), false))
            }
            MidiMessage::NoteOn { .. }
            | MidiMessage::NoteOff { .. }
            | MidiMessage::ProgramChange { .. }
            | MidiMessage::ControlDelta { .. } => None,
        }
    }
}

/// One continuous value waiting for the app.
#[derive(Debug)]
struct Pending {
    device: Arc<str>,
    source: Continuous,
    /// Which half of a CC's range the value is in.
    high: bool,
    message: MidiMessage,
}

/// One stick or trigger value waiting for the app.
#[derive(Debug)]
struct PendingAxis {
    device: Arc<str>,
    axis: PadAxis,
    value: f32,
}

impl PendingAxis {
    /// Which part of the travel a value is in: a value is never folded into
    /// one on the other side of half way.
    fn part(value: f32) -> i8 {
        if value >= 0.5 {
            1
        } else if value <= -0.5 {
            -1
        } else {
            0
        }
    }
}

/// The continuous values waiting for the app, oldest source first.
#[derive(Debug)]
struct Latest {
    pending: Vec<Pending>,
    axes: Vec<PendingAxis>,
}

impl Latest {
    /// Empty tables. They never grow past [`LATEST`] and [`LATEST_AXES`], so
    /// offering a value never allocates.
    fn new() -> Self {
        Self {
            pending: Vec::with_capacity(LATEST),
            axes: Vec::with_capacity(LATEST_AXES),
        }
    }

    /// Takes a stick or trigger's `value`. `false` when the table is full
    /// and it was dropped.
    fn offer_axis(&mut self, device: &Arc<str>, axis: PadAxis, value: f32) -> bool {
        if let Some(newest) = self
            .axes
            .iter_mut()
            .rev()
            .find(|p| p.axis == axis && *p.device == **device)
            && PendingAxis::part(newest.value) == PendingAxis::part(value)
        {
            newest.value = value;
            return true;
        }
        if self.axes.len() >= LATEST_AXES {
            return false;
        }
        self.axes.push(PendingAxis {
            device: Arc::clone(device),
            axis,
            value,
        });
        true
    }

    /// Takes `message`, a value of `source` on `device`. It replaces the
    /// newest waiting value of the same source when that one is in the same
    /// half of the range, and joins the end of the table otherwise. `false`
    /// when the table is full and the value was dropped.
    fn offer(
        &mut self,
        device: &Arc<str>,
        source: Continuous,
        high: bool,
        message: MidiMessage,
    ) -> bool {
        if let Some(newest) = self
            .pending
            .iter_mut()
            .rev()
            .find(|p| p.source == source && *p.device == **device)
            && newest.high == high
            && !matches!(newest.message, MidiMessage::ControlDelta { .. })
        {
            newest.message = message;
            return true;
        }
        if self.pending.len() >= LATEST {
            return false;
        }
        self.pending.push(Pending {
            device: Arc::clone(device),
            source,
            high,
            message,
        });
        true
    }
}

impl Latest {
    /// Adds `steps` clicks of an encoder to the waiting total for `source`
    /// on `device`, or starts one. `false` when the table is full.
    fn offer_steps(&mut self, device: &Arc<str>, channel: u8, controller: u8, steps: i16) -> bool {
        let source = Continuous::Control(channel, controller);
        if let Some(waiting) = self.pending.iter_mut().rev().find(|p| {
            p.source == source
                && *p.device == **device
                && matches!(p.message, MidiMessage::ControlDelta { .. })
        }) && let MidiMessage::ControlDelta { steps: total, .. } = &mut waiting.message
        {
            *total = total.saturating_add(steps);
            return true;
        }
        if self.pending.len() >= LATEST {
            return false;
        }
        self.pending.push(Pending {
            device: Arc::clone(device),
            source,
            high: false,
            message: MidiMessage::ControlDelta {
                channel,
                controller,
                steps,
            },
        });
        true
    }
}

/// The workers' end of the queues.
#[derive(Clone)]
pub(crate) struct Tx {
    queue: SyncSender<Event>,
    latest: Arc<Mutex<Latest>>,
    relative: Arc<RwLock<Vec<RelativeCc>>>,
    dropped: Arc<AtomicU64>,
}

impl Tx {
    /// Queues an event, or counts it as dropped. A continuous MIDI value
    /// goes to the table of latest values, whose lock [`Hub::drain`] holds
    /// only to move at most [`LATEST`] small entries; nothing else waits.
    pub(crate) fn send(&self, event: Event) {
        if let Event::Input(InputEvent::Pad {
            device,
            message: PadMessage::Axis { axis, value },
        }) = &event
        {
            let kept = self
                .latest
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .offer_axis(device, *axis, *value);
            if !kept {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }
        if let Event::Input(InputEvent::Midi { device, message }) = &event
            && let Some((channel, controller, steps)) = self
                .relative
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .find_map(|entry| entry.clicks(device, message))
        {
            // An encoder's click is a change to add up, not a position to
            // replace; a value that means "no movement" is nothing.
            if steps != 0
                && !self
                    .latest
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .offer_steps(device, channel, controller, steps)
            {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }
        if let Event::Input(InputEvent::Midi { device, message }) = &event
            && let Some((source, high)) = Continuous::of(message)
        {
            let kept = self
                .latest
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .offer(device, source, high, *message);
            if !kept {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }
        if self.queue.try_send(event).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Lets go of what a device that went away was holding (D1161). Unlike
    /// [`Self::send`] it is ordered even for a continuous value: it must
    /// come before the "device lost" report that follows, which makes faders
    /// pick up again, and a value of the same source still waiting must not
    /// come after it.
    #[cfg(any(feature = "midi", test))]
    pub(crate) fn release(&self, device: &Arc<str>, message: MidiMessage) {
        if let Some((source, _)) = Continuous::of(&message) {
            self.latest
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pending
                .retain(|p| p.source != source || *p.device != **device);
        }
        let event = Event::Input(InputEvent::Midi {
            device: Arc::clone(device),
            message,
        });
        if let Err(error) = self.queue.try_send(event) {
            // A full queue: a note off is lost as any note is, but a
            // continuous value still has the table.
            let (std::sync::mpsc::TrySendError::Full(event)
            | std::sync::mpsc::TrySendError::Disconnected(event)) = error;
            self.send(event);
        }
    }

    /// [`Self::release`] for a game controller: `message` lets go of a stick,
    /// a trigger or a button of a pad that went away.
    pub(crate) fn release_pad(&self, device: &Arc<str>, message: PadMessage) {
        if let PadMessage::Axis { axis: gone, .. } = message {
            self.latest
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .axes
                .retain(|p| p.axis != gone || *p.device != **device);
        }
        let event = Event::Input(InputEvent::Pad {
            device: Arc::clone(device),
            message,
        });
        if let Err(error) = self.queue.try_send(event) {
            // A full queue: the table still takes a stick, and a button is
            // counted as dropped.
            let (std::sync::mpsc::TrySendError::Full(event)
            | std::sync::mpsc::TrySendError::Disconnected(event)) = error;
            self.send(event);
        }
    }

    /// Queues a status report.
    pub(crate) fn status(&self, status: Status) {
        self.send(Event::Status(status));
    }

    /// A queue of `capacity` and its receiving end, with no hub behind it,
    /// for a worker's tests. Continuous MIDI values go to a table nothing
    /// drains; the OSC worker sends none.
    #[cfg(test)]
    pub(crate) fn detached(capacity: usize) -> (Self, Receiver<Event>) {
        let (queue, events) = sync_channel(capacity);
        let tx = Self {
            queue,
            latest: Arc::new(Mutex::new(Latest::new())),
            relative: Arc::new(RwLock::new(Vec::new())),
            dropped: Arc::new(AtomicU64::new(0)),
        };
        (tx, events)
    }
}

/// A command for the OSC worker.
pub(crate) enum OscControl {
    /// Listen here (replacing any listener), or stop.
    Bind(Option<std::net::SocketAddr>),
    /// Exit.
    Shutdown,
}

/// A command for the MIDI worker.
pub(crate) enum MidiControl {
    /// New settings.
    #[cfg_attr(
        not(feature = "midi"),
        expect(
            dead_code,
            reason = "only the device worker reads the settings; the build without `midi` just waits to be stopped"
        )
    )]
    Settings(MidiSettings),
    /// Look at the ports again now.
    Rescan,
    /// Exit.
    Shutdown,
}

/// The handle on the workers.
pub struct Hub {
    events: Receiver<Event>,
    latest: Arc<Mutex<Latest>>,
    relative: Arc<RwLock<Vec<RelativeCc>>>,
    osc: Sender<OscControl>,
    midi: Sender<MidiControl>,
    pads: Sender<PadControl>,
    clock: crate::clock::MidiClock,
    dropped: Arc<AtomicU64>,
    reported_dropped: u64,
    threads: Vec<JoinHandle<()>>,
}

impl Hub {
    /// Starts the workers. OSC listens only if `osc.enabled`; MIDI opens
    /// devices only if `midi.enabled`, and game controllers are heard only
    /// if `pads.enabled`. A worker that cannot start is reported as a status
    /// and the hub carries on without it.
    pub fn start(
        midi_settings: &MidiSettings,
        osc_settings: &OscSettings,
        pad_settings: &PadSettings,
    ) -> Self {
        Self::start_with(
            midi_settings,
            osc_settings,
            pad_settings,
            pad_worker::system(),
        )
    }

    /// [`Self::start`] with game controllers from `driver` instead of the
    /// system's, so a test can be the pad.
    pub fn start_with(
        midi_settings: &MidiSettings,
        osc_settings: &OscSettings,
        pad_settings: &PadSettings,
        driver: DriverFactory,
    ) -> Self {
        let (queue, events) = sync_channel(QUEUE);
        let latest = Arc::new(Mutex::new(Latest::new()));
        let dropped = Arc::new(AtomicU64::new(0));
        let relative = Arc::new(RwLock::new(Vec::new()));
        let tx = Tx {
            queue,
            latest: Arc::clone(&latest),
            relative: Arc::clone(&relative),
            dropped: Arc::clone(&dropped),
        };
        let (osc_ctl, osc_rx) = channel();
        let (midi_ctl, midi_rx) = channel();
        let (pad_ctl, pad_rx) = channel();
        let mut threads = Vec::new();

        let osc_tx = tx.clone();
        match std::thread::Builder::new()
            .name("strobe-osc".into())
            .spawn(move || listener::run(&osc_rx, &osc_tx))
        {
            Ok(handle) => threads.push(handle),
            Err(error) => tx.status(Status::OscError(format!(
                "could not start the OSC worker: {error}"
            ))),
        }
        let midi_tx = tx.clone();
        let initial = midi_settings.clone();
        let clock = crate::clock::MidiClock::default();
        let midi_clock = clock.clone();
        match std::thread::Builder::new()
            .name("strobe-midi".into())
            .spawn(move || midi::run(&midi_rx, &midi_tx, midi_clock, initial))
        {
            Ok(handle) => threads.push(handle),
            Err(error) => tx.status(Status::MidiUnavailable(format!(
                "could not start the MIDI worker: {error}"
            ))),
        }
        let pad_tx = tx.clone();
        let initial = pad_settings.clone();
        match std::thread::Builder::new()
            .name("strobe-gamepad".into())
            .spawn(move || pad_worker::run(&pad_rx, &pad_tx, initial, driver))
        {
            Ok(handle) => threads.push(handle),
            Err(error) => tx.status(Status::PadsUnavailable(format!(
                "could not start the game controller worker: {error}"
            ))),
        }
        let hub = Self {
            events,
            latest,
            relative,
            osc: osc_ctl,
            midi: midi_ctl,
            pads: pad_ctl,
            clock,
            dropped,
            reported_dropped: 0,
            threads,
        };
        hub.set_osc(osc_settings);
        hub
    }

    /// Applies new OSC settings: starts, moves or stops the listener.
    pub fn set_osc(&self, settings: &OscSettings) {
        let addr = settings.enabled.then(|| settings.bind_addr());
        // A closed channel means the OSC worker has stopped (shutdown); there
        // is nothing to apply.
        let _ = self.osc.send(OscControl::Bind(addr));
    }

    /// Says which controllers are endless encoders, so their clicks are
    /// summed instead of replaced (D942). The app calls it when its
    /// mappings change; a call that changes nothing costs one comparison.
    pub fn set_relative(&self, entries: &[RelativeCc]) {
        let mut current = self
            .relative
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if current.as_slice() != entries {
            *current = entries.to_vec();
        }
    }

    /// [`Self::set_relative`] from the engine's mappings, doing nothing (and
    /// allocating nothing) when the hub already has them.
    pub fn sync_relative(&self, engine: &crate::engine::Engine) {
        let in_sync =
            engine.relative_in_sync(&self.relative.read().unwrap_or_else(PoisonError::into_inner));
        if !in_sync {
            self.set_relative(&engine.relative_sources());
        }
    }

    /// The MIDI clock of the open devices, for the app to read a tempo from
    /// (P-20).
    pub fn midi_clock(&self) -> &crate::clock::MidiClock {
        &self.clock
    }

    /// Applies new MIDI settings.
    pub fn set_midi(&self, settings: &MidiSettings) {
        // A closed channel means the MIDI worker has stopped (shutdown);
        // there is nothing to apply.
        let _ = self.midi.send(MidiControl::Settings(settings.clone()));
    }

    /// Asks the MIDI worker to look at the ports now (a "Refresh" button).
    pub fn rescan_midi(&self) {
        // A closed channel means the MIDI worker has stopped (shutdown);
        // there is nothing to rescan.
        let _ = self.midi.send(MidiControl::Rescan);
    }

    /// Applies new game controller settings.
    pub fn set_pads(&self, settings: &PadSettings) {
        // A closed channel means the worker has stopped (shutdown); there is
        // nothing to apply.
        let _ = self.pads.send(PadControl::Settings(settings.clone()));
    }

    /// Moves up to `max` queued events into `out` without blocking: the
    /// ordered ones oldest first, then the latest continuous values, oldest
    /// source first. When messages were dropped since the last call, a
    /// [`Status::Dropped`] with the new total is appended.
    pub fn drain(&mut self, max: usize, out: &mut Vec<Event>) {
        let mut taken = 0;
        while taken < max {
            match self.events.try_recv() {
                Ok(event) => out.push(event),
                Err(_) => break,
            }
            taken += 1;
        }
        let room = max - taken;
        if room > 0 {
            let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
            let count = room.min(latest.pending.len());
            out.extend(latest.pending.drain(..count).map(|pending| {
                Event::Input(InputEvent::Midi {
                    device: pending.device,
                    message: pending.message,
                })
            }));
            let count = (room - count).min(latest.axes.len());
            out.extend(latest.axes.drain(..count).map(|pending| {
                Event::Input(InputEvent::Pad {
                    device: pending.device,
                    message: PadMessage::Axis {
                        axis: pending.axis,
                        value: pending.value,
                    },
                })
            }));
        }
        let total = self.dropped.load(Ordering::Relaxed);
        if total != self.reported_dropped {
            self.reported_dropped = total;
            out.push(Event::Status(Status::Dropped(total)));
        }
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        // A worker that has already stopped needs no shutdown message.
        let _ = self.osc.send(OscControl::Shutdown);
        // A worker that has already stopped needs no shutdown message.
        let _ = self.midi.send(MidiControl::Shutdown);
        // A worker that has already stopped needs no shutdown message.
        let _ = self.pads.send(PadControl::Shutdown);
        for handle in self.threads.drain(..) {
            // Waits for the workers; a panic in one already aborted the
            // process in release builds.
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Arg, InputEvent};
    use anyhow::{Result, anyhow};
    use std::net::{SocketAddr, UdpSocket};
    use std::time::{Duration, Instant};

    fn no_pads() -> PadSettings {
        PadSettings {
            enabled: false,
            ..PadSettings::default()
        }
    }

    fn quiet_midi() -> MidiSettings {
        MidiSettings {
            enabled: false,
            disabled_devices: Vec::new(),
            feedback: false,
        }
    }

    /// Drains until `wanted` accepts an event or two seconds pass.
    fn wait_for(hub: &mut Hub, wanted: impl FnMut(&Event) -> bool) -> Option<Event> {
        wait_for_within(hub, Duration::from_secs(3), wanted)
    }

    /// [`wait_for`] with its own limit. Returns the moment the event comes,
    /// so a long limit costs nothing on a pass.
    fn wait_for_within(
        hub: &mut Hub,
        within: Duration,
        mut wanted: impl FnMut(&Event) -> bool,
    ) -> Option<Event> {
        let limit = Instant::now() + within;
        let mut buffer = Vec::new();
        while Instant::now() < limit {
            hub.drain(64, &mut buffer);
            if let Some(found) = buffer.drain(..).find(|e| wanted(e)) {
                return Some(found);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }

    fn listening(hub: &mut Hub) -> Result<SocketAddr> {
        match wait_for(hub, |e| matches!(e, Event::Status(Status::OscListening(_)))) {
            Some(Event::Status(Status::OscListening(addr))) => Ok(addr),
            other => Err(anyhow!("never started listening: {other:?}")),
        }
    }

    #[test]
    fn a_release_comes_before_the_lost_report_and_after_nothing_of_its_own() -> Result<()> {
        let (tx, events) = Tx::detached(8);
        let device: Arc<str> = Arc::from("pad");
        let cc = |value| MidiMessage::ControlChange {
            channel: 0,
            controller: 20,
            value,
        };
        // The press the frame loop, stalled, has not taken yet.
        tx.send(Event::Input(InputEvent::Midi {
            device: Arc::clone(&device),
            message: cc(127),
        }));
        tx.release(&device, cc(0));
        tx.status(Status::DeviceLost("pad".into()));
        assert_eq!(
            events.try_recv()?,
            Event::Input(InputEvent::Midi {
                device: Arc::clone(&device),
                message: cc(0),
            }),
            "the release first"
        );
        assert!(
            matches!(events.try_recv()?, Event::Status(Status::DeviceLost(_))),
            "then the report"
        );
        let waiting = tx.latest.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(
            waiting.pending.is_empty(),
            "the press is not left to come after: {waiting:?}"
        );
        Ok(())
    }

    #[test]
    fn udp_messages_arrive_as_typed_events_end_to_end() -> Result<()> {
        let osc = OscSettings {
            enabled: true,
            port: 0,
            ..OscSettings::default()
        };
        let mut hub = Hub::start(&quiet_midi(), &osc, &no_pads());
        let addr = listening(&mut hub)?;
        assert!(addr.ip().is_loopback(), "bound to loopback: {addr}");
        let client = UdpSocket::bind("127.0.0.1:0")?;
        let bytes = crate::osc::encode("/strobe/control/speed", &[Arg::Float(0.75)])
            .ok_or_else(|| anyhow!("encode"))?;
        client.send_to(&bytes, addr)?;
        let got = wait_for(&mut hub, |e| matches!(e, Event::Input(_)))
            .ok_or_else(|| anyhow!("no message arrived"))?;
        let Event::Input(InputEvent::Osc(message)) = got else {
            return Err(anyhow!("unexpected {got:?}"));
        };
        assert_eq!(message.address, "/strobe/control/speed", "address");
        assert_eq!(message.args, vec![Arg::Float(0.75)], "argument");
        Ok(())
    }

    #[test]
    fn garbage_datagrams_are_ignored_and_the_listener_carries_on() -> Result<()> {
        let osc = OscSettings {
            enabled: true,
            port: 0,
            ..OscSettings::default()
        };
        let mut hub = Hub::start(&quiet_midi(), &osc, &no_pads());
        let addr = listening(&mut hub)?;
        let client = UdpSocket::bind("127.0.0.1:0")?;
        client.send_to(b"\xff\xfe not osc", addr)?;
        client.send_to(&[], addr)?;
        let bytes = crate::osc::encode("/after", &[]).ok_or_else(|| anyhow!("encode"))?;
        client.send_to(&bytes, addr)?;
        let got = wait_for(&mut hub, |e| matches!(e, Event::Input(_)))
            .ok_or_else(|| anyhow!("the good message after the bad ones never arrived"))?;
        assert!(
            matches!(&got, Event::Input(InputEvent::Osc(m)) if m.address == "/after"),
            "{got:?}"
        );
        Ok(())
    }

    #[test]
    fn switching_osc_off_stops_the_listener_and_on_again_rebinds() -> Result<()> {
        let mut settings = OscSettings {
            enabled: true,
            port: 0,
            ..OscSettings::default()
        };
        let mut hub = Hub::start(&quiet_midi(), &settings, &no_pads());
        listening(&mut hub)?;
        settings.enabled = false;
        hub.set_osc(&settings);
        wait_for(&mut hub, |e| matches!(e, Event::Status(Status::OscStopped)))
            .ok_or_else(|| anyhow!("no stop report"))?;
        settings.enabled = true;
        hub.set_osc(&settings);
        listening(&mut hub)?;
        Ok(())
    }

    #[test]
    fn a_port_that_is_taken_is_reported_and_not_a_crash() -> Result<()> {
        let squatter = UdpSocket::bind("127.0.0.1:0")?;
        let taken = squatter.local_addr()?.port();
        let osc = OscSettings {
            enabled: true,
            port: taken,
            ..OscSettings::default()
        };
        let mut hub = Hub::start(&quiet_midi(), &osc, &no_pads());
        let got = wait_for(&mut hub, |e| {
            matches!(e, Event::Status(Status::OscError(_)))
        })
        .ok_or_else(|| anyhow!("no error report"))?;
        if let Event::Status(Status::OscError(message)) = got {
            assert!(
                message.contains(&taken.to_string()),
                "names the port: {message}"
            );
        }
        Ok(())
    }

    /// A hub with no workers behind it whose ordered queue holds
    /// `capacity`, and the workers' end of it.
    fn rig(capacity: usize) -> (Tx, Hub) {
        let (queue, events) = sync_channel(capacity);
        let latest = Arc::new(Mutex::new(Latest::new()));
        let dropped = Arc::new(AtomicU64::new(0));
        let relative = Arc::new(RwLock::new(Vec::new()));
        let tx = Tx {
            queue,
            latest: Arc::clone(&latest),
            relative: Arc::clone(&relative),
            dropped: Arc::clone(&dropped),
        };
        // The workers' ends are dropped: the hub's shutdown messages then
        // go nowhere, which it allows.
        let (osc, _) = channel();
        let (midi, _) = channel();
        let (pads, _) = channel();
        let hub = Hub {
            events,
            latest,
            relative,
            osc,
            midi,
            pads,
            clock: crate::clock::MidiClock::default(),
            dropped,
            reported_dropped: 0,
            threads: Vec::new(),
        };
        (tx, hub)
    }

    /// Sends `message` from `device` as the MIDI callback does.
    fn midi(tx: &Tx, device: &Arc<str>, message: MidiMessage) {
        tx.send(Event::Input(InputEvent::Midi {
            device: Arc::clone(device),
            message,
        }));
    }

    fn cc(channel: u8, controller: u8, value: u8) -> MidiMessage {
        MidiMessage::ControlChange {
            channel,
            controller,
            value,
        }
    }

    /// The MIDI messages in `events`, with their devices, in order.
    fn messages(events: &[Event]) -> Vec<(String, MidiMessage)> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::Input(InputEvent::Midi { device, message }) => {
                    Some((device.to_string(), *message))
                }
                Event::Input(InputEvent::Osc(_) | InputEvent::Pad { .. }) | Event::Status(_) => {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn ten_encoder_clicks_in_one_frame_arrive_as_ten() -> Result<()> {
        let (tx, mut hub) = rig(16);
        hub.set_relative(&[RelativeCc {
            device: None,
            channel: 1,
            controller: 16,
            encoder: Encoder::TwosComplement,
        }]);
        let device: Arc<str> = Arc::from("knobs");
        for _ in 0..10 {
            midi(&tx, &device, cc(0, 16, 1));
        }
        midi(&tx, &device, cc(0, 16, 127));
        midi(&tx, &device, cc(0, 17, 5));
        let mut out = Vec::new();
        hub.drain(100, &mut out);
        assert_eq!(
            messages(&out),
            vec![
                (
                    "knobs".to_string(),
                    MidiMessage::ControlDelta {
                        channel: 0,
                        controller: 16,
                        steps: 9
                    }
                ),
                ("knobs".to_string(), cc(0, 17, 5)),
            ],
            "ten right and one left sum to nine; a fader beside it still folds"
        );
        Ok(())
    }

    #[test]
    fn pressure_folds_like_a_fader_and_keeps_the_note_of_a_key() -> Result<()> {
        let (tx, mut hub) = rig(16);
        let device: Arc<str> = Arc::from("pads");
        for value in [10, 20, 30] {
            midi(
                &tx,
                &device,
                MidiMessage::ChannelPressure { channel: 0, value },
            );
            midi(
                &tx,
                &device,
                MidiMessage::KeyPressure {
                    channel: 0,
                    note: 36,
                    value,
                },
            );
            midi(
                &tx,
                &device,
                MidiMessage::KeyPressure {
                    channel: 0,
                    note: 37,
                    value: value + 1,
                },
            );
        }
        let mut out = Vec::new();
        hub.drain(100, &mut out);
        assert_eq!(
            messages(&out).len(),
            3,
            "one waiting value for each of three sources: {out:?}"
        );
        Ok(())
    }

    #[test]
    fn a_full_queue_drops_and_counts_instead_of_blocking() -> Result<()> {
        let (tx, mut hub) = rig(2);
        let started = Instant::now();
        for _ in 0..10 {
            tx.status(Status::OscStopped);
        }
        assert!(
            started.elapsed() < Duration::from_millis(2000),
            "never blocked"
        );
        let mut out = Vec::new();
        hub.drain(100, &mut out);
        assert_eq!(
            out.len(),
            3,
            "the two that fit, then the drop report: {out:?}"
        );
        assert_eq!(
            out.last(),
            Some(&Event::Status(Status::Dropped(8))),
            "eight were dropped"
        );
        out.clear();
        hub.drain(100, &mut out);
        assert!(out.is_empty(), "reported once");
        Ok(())
    }

    #[test]
    fn drain_takes_no_more_than_it_is_asked_for() -> Result<()> {
        let (tx, mut hub) = rig(16);
        let device: Arc<str> = Arc::from("faders");
        for _ in 0..10 {
            tx.status(Status::OscStopped);
        }
        for controller in 0..4 {
            midi(&tx, &device, cc(0, controller, 10));
        }
        let mut out = Vec::new();
        hub.drain(4, &mut out);
        assert_eq!(out.len(), 4, "four");
        hub.drain(8, &mut out);
        assert_eq!(out.len(), 12, "the six ordered ones, then two faders");
        hub.drain(100, &mut out);
        assert_eq!(out.len(), 14, "the last two faders on the next call");
        Ok(())
    }

    #[test]
    fn a_fader_flood_keeps_the_latest_value_and_never_drops_a_note() -> Result<()> {
        // A stalled frame loop (a shader compile, a window drag on Windows)
        // while a fader sweeps at 1 kHz and a wheel is held moving, with a
        // pad played through it: 100,000 continuous messages and 200 notes,
        // nothing drained. Before D421 they shared one queue of 2048, which
        // the fader filled in two seconds; every note after that, note offs
        // included, was dropped.
        let (tx, mut hub) = rig(QUEUE);
        let device: Arc<str> = Arc::from("nanoKONTROL2");
        let mut notes = Vec::new();
        for i in 0..100_000_u32 {
            let value = 64 + u8::try_from(i % 64)?;
            midi(&tx, &device, cc(0, 7, value));
            let bend = u16::try_from(i % 16_384)?;
            midi(
                &tx,
                &device,
                MidiMessage::PitchBend {
                    channel: 1,
                    value: bend,
                },
            );
            if i % 1000 == 0 {
                let note = u8::try_from(i / 1000)?;
                let on = MidiMessage::NoteOn {
                    channel: 9,
                    note,
                    velocity: 100,
                };
                let off = MidiMessage::NoteOff { channel: 9, note };
                midi(&tx, &device, on);
                midi(&tx, &device, off);
                notes.extend([on, off]);
            }
        }
        let mut out = Vec::new();
        hub.drain(usize::MAX, &mut out);
        assert!(
            !out.iter()
                .any(|event| matches!(event, Event::Status(Status::Dropped(_)))),
            "nothing was dropped"
        );
        let got = messages(&out);
        let played: Vec<MidiMessage> = got
            .iter()
            .map(|(_, message)| *message)
            .filter(|message| Continuous::of(message).is_none())
            .collect();
        assert_eq!(played, notes, "every note on and off, in order");
        let continuous: Vec<MidiMessage> = got
            .iter()
            .map(|(_, message)| *message)
            .filter(|message| Continuous::of(message).is_some())
            .collect();
        assert_eq!(
            continuous,
            vec![
                cc(0, 7, 64 + u8::try_from(99_999 % 64)?),
                MidiMessage::PitchBend {
                    channel: 1,
                    value: u16::try_from(99_999 % 16_384)?,
                },
            ],
            "one entry per source, holding its latest value"
        );
        assert_eq!(out.len(), 202, "the queue held 202 events, not 200,200");
        Ok(())
    }

    #[test]
    fn a_cc_button_press_and_release_in_one_frame_both_arrive() -> Result<()> {
        // A nanoKONTROL2 button is a CC: 127 down, 0 up. Pressed twice
        // within one stalled frame, the presses must survive coalescing; a
        // fader moving within one half of its range still folds.
        let (tx, mut hub) = rig(QUEUE);
        let device: Arc<str> = Arc::from("nanoKONTROL2");
        for value in [127, 0, 127, 0] {
            midi(&tx, &device, cc(0, 41, value));
        }
        for value in [10, 20, 30] {
            midi(&tx, &device, cc(0, 0, value));
        }
        let mut out = Vec::new();
        hub.drain(usize::MAX, &mut out);
        let values: Vec<MidiMessage> = messages(&out).into_iter().map(|(_, m)| m).collect();
        assert_eq!(
            values,
            vec![
                cc(0, 41, 127),
                cc(0, 41, 0),
                cc(0, 41, 127),
                cc(0, 41, 0),
                cc(0, 0, 30),
            ],
            "each press and release, and the fader's latest value"
        );
        Ok(())
    }

    #[test]
    fn the_same_controller_on_two_devices_or_channels_is_two_sources() -> Result<()> {
        let (tx, mut hub) = rig(QUEUE);
        let left: Arc<str> = Arc::from("deck A");
        let right: Arc<str> = Arc::from("deck B");
        for value in [1, 2, 3] {
            midi(&tx, &left, cc(0, 7, value));
            midi(&tx, &right, cc(0, 7, value + 10));
            midi(&tx, &left, cc(1, 7, value + 20));
        }
        let mut out = Vec::new();
        hub.drain(usize::MAX, &mut out);
        assert_eq!(
            messages(&out),
            vec![
                ("deck A".to_string(), cc(0, 7, 3)),
                ("deck B".to_string(), cc(0, 7, 13)),
                ("deck A".to_string(), cc(1, 7, 23)),
            ],
            "latest per (device, channel, controller)"
        );
        Ok(())
    }

    #[test]
    fn the_table_of_latest_values_is_bounded_and_counts_what_it_drops() -> Result<()> {
        // A controller sending every CC on every channel (more sources than
        // the table holds) cannot grow it, and still cannot crowd out a note.
        let (tx, mut hub) = rig(QUEUE);
        let device: Arc<str> = Arc::from("flood");
        let mut sent = 0_u64;
        for channel in 0..16 {
            for controller in 0..120 {
                midi(&tx, &device, cc(channel, controller, 5));
                sent += 1;
            }
        }
        let off = MidiMessage::NoteOff {
            channel: 0,
            note: 60,
        };
        midi(&tx, &device, off);
        let mut out = Vec::new();
        hub.drain(usize::MAX, &mut out);
        let dropped = sent - LATEST as u64;
        assert_eq!(
            out.last(),
            Some(&Event::Status(Status::Dropped(dropped))),
            "the sources past the table's size are counted"
        );
        let got = messages(&out);
        assert_eq!(got.len(), LATEST + 1, "the table and the note");
        assert_eq!(
            got.first().map(|(_, m)| *m),
            Some(off),
            "the note off was kept, and comes first"
        );
        Ok(())
    }

    #[test]
    fn the_midi_worker_reports_unavailable_or_an_empty_list_without_hardware() -> Result<()> {
        let mut hub = Hub::start(
            &MidiSettings::default(),
            &OscSettings::default(),
            &no_pads(),
        );
        // Opening Windows MIDI took 3.6 s on a loaded CI runner (#153's
        // Windows job, 2026-12-02), past the usual three seconds.
        let got = wait_for_within(&mut hub, Duration::from_secs(20), |e| {
            matches!(
                e,
                Event::Status(Status::MidiUnavailable(_) | Status::Devices(_))
            )
        });
        assert!(
            got.is_some(),
            "a machine with no MIDI says so rather than saying nothing"
        );
        Ok(())
    }

    /// A pad played by a test: what it is told to do, in order.
    struct Script(Receiver<crate::pad_worker::DriverEvent>);

    impl crate::pad_worker::Driver for Script {
        fn next(&mut self, wait: Duration) -> Option<crate::pad_worker::DriverEvent> {
            self.0.recv_timeout(wait).ok()
        }
    }

    /// A hub whose game controllers are what the sender says.
    fn scripted(pads: &PadSettings) -> (Hub, Sender<crate::pad_worker::DriverEvent>) {
        let (play, script) = channel();
        let mut script = Some(script);
        let hub = Hub::start_with(
            &quiet_midi(),
            &OscSettings::default(),
            pads,
            Box::new(move || {
                script
                    .take()
                    .map(|events| Box::new(Script(events)) as Box<dyn crate::pad_worker::Driver>)
                    .ok_or_else(|| "started twice".to_string())
            }),
        );
        (hub, play)
    }

    #[test]
    fn a_pad_is_heard_unplugged_and_heard_again_under_the_same_name() -> Result<()> {
        use crate::gamepad::PadButton;
        use crate::pad_worker::DriverEvent;
        let (mut hub, play) = scripted(&PadSettings::default());
        let connect = |pad| DriverEvent::Connected {
            pad,
            name: "Xbox Controller".to_string(),
        };
        let press = |pad| DriverEvent::Button {
            pad,
            button: PadButton::South,
            down: true,
        };
        let heard = |event: &Event| {
            matches!(event, Event::Input(InputEvent::Pad { device, message:
                PadMessage::Button { down: true, .. } }) if &**device == "Xbox Controller")
        };
        play.send(connect(0))?;
        play.send(press(0))?;
        wait_for(&mut hub, heard).ok_or_else(|| anyhow!("the press never arrived"))?;
        play.send(DriverEvent::Disconnected { pad: 0 })?;
        wait_for(&mut hub, |e| matches!(e, Event::Status(Status::PadLost(_))))
            .ok_or_else(|| anyhow!("never reported lost"))?;
        // Into another socket, with no restart of anything.
        play.send(connect(3))?;
        play.send(press(3))?;
        wait_for(&mut hub, heard).ok_or_else(|| anyhow!("not heard after the replug"))?;
        Ok(())
    }

    #[test]
    fn switching_pads_off_lets_go_of_them_and_stops_the_driver() -> Result<()> {
        use crate::pad_worker::DriverEvent;
        let (mut hub, play) = scripted(&PadSettings::default());
        play.send(DriverEvent::Connected {
            pad: 0,
            name: "pad".to_string(),
        })?;
        play.send(DriverEvent::Axis {
            pad: 0,
            axis: PadAxis::LeftX,
            value: 1.0,
        })?;
        let at = |wanted: f32| {
            move |event: &Event| {
                matches!(event, Event::Input(InputEvent::Pad { message:
                    PadMessage::Axis { value, .. }, .. }) if *value == wanted)
            }
        };
        wait_for(&mut hub, at(1.0)).ok_or_else(|| anyhow!("the push never arrived"))?;
        hub.set_pads(&no_pads());
        // In one drain or several: let go, lost, then an empty list.
        let mut seen = Vec::new();
        let limit = Instant::now() + Duration::from_secs(3);
        let gone = |e: &Event| matches!(e, Event::Status(Status::Pads(list)) if list.is_empty());
        while Instant::now() < limit && !seen.iter().any(gone) {
            hub.drain(64, &mut seen);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            matches!(seen.first(), Some(event) if at(0.0)(event)),
            "let go first: {seen:?}"
        );
        assert!(seen.iter().any(gone), "not listed any more: {seen:?}");
        assert!(
            play.send(DriverEvent::Disconnected { pad: 0 }).is_err(),
            "dropped"
        );
        Ok(())
    }

    #[test]
    fn a_trigger_pulled_and_let_go_in_one_frame_arrives_as_both() {
        let (tx, mut hub) = rig(QUEUE);
        let pad: Arc<str> = Arc::from("pad");
        for value in [0.2, 0.6, 1.0, 0.7, 0.3, 0.0] {
            tx.send(Event::Input(InputEvent::Pad {
                device: Arc::clone(&pad),
                message: PadMessage::Axis {
                    axis: PadAxis::RightTrigger,
                    value,
                },
            }));
        }
        let mut out = Vec::new();
        hub.drain(64, &mut out);
        let values: Vec<f32> = out
            .iter()
            .filter_map(|event| match event {
                Event::Input(InputEvent::Pad {
                    message: PadMessage::Axis { value, .. },
                    ..
                }) => Some(*value),
                Event::Input(_) | Event::Status(_) => None,
            })
            .collect();
        assert_eq!(values, [0.2, 0.7, 0.0], "the newest of each part");
    }

    /// The system's own driver starts and stops cleanly with no pad there.
    #[test]
    fn the_real_pad_worker_reports_a_list_or_why_not() -> Result<()> {
        let mut hub = Hub::start(
            &quiet_midi(),
            &OscSettings::default(),
            &PadSettings::default(),
        );
        wait_for_within(&mut hub, Duration::from_secs(20), |e| {
            matches!(
                e,
                Event::Status(Status::Pads(_) | Status::PadsUnavailable(_))
            )
        })
        .ok_or_else(|| anyhow!("the worker said nothing"))?;
        Ok(())
    }
}

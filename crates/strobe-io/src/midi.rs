// ============================================================================
// Module:       strobe_io::midi
// Description:  The MIDI worker thread: finds input devices, opens them,
//               notices when one is unplugged or plugged back in, and
//               forwards parsed messages.
//
// Dependencies: midir (feature `midi`); crate::{hub, message, event, config}
// ============================================================================

//! The MIDI worker (D171).
//!
//! `midir` has no hot-plug notification, so the worker **polls**: once a
//! second it lists the input ports and compares them with the devices it has
//! open.
//!
//! - A port that appeared and is not switched off is opened
//!   ([`Status::DeviceFound`]). If opening fails (on Windows another program
//!   may hold the device) the error goes into the device's entry
//!   ([`DeviceInfo::error`]) and is not retried every second; unplugging and
//!   replugging, or the Refresh button, tries again.
//! - A device that is open and no longer listed is closed and reported
//!   ([`Status::DeviceLost`]). It is opened again when it comes back, with the
//!   same key, so its mappings (which name the key) work again without any
//!   action. A connection also remembers midir's id of the port it was
//!   opened on, and is closed and opened again when its key is listed on
//!   another port: of two devices with one name, unplugging the first gives
//!   the second the plain key.
//! - No MIDI service at all (no ALSA sequencer in a container, no driver) is
//!   one [`Status::MidiUnavailable`], retried every few seconds in case it
//!   appears. Nothing here can take the app down.
//!
//! Each open device's callback runs on midir's own thread. It parses the
//! bytes ([`crate::message::parse`]) and hands the message to the hub, which
//! keeps only the latest value of a CC or pitch bend per source and queues
//! notes and program changes in order (D421); it never blocks on the app,
//! never allocates beyond the event, and drops what it cannot queue.
//!
//! Without the `midi` feature this module only reports that MIDI is not
//! built in.
//!
//! [`Status::DeviceFound`]: crate::event::Status::DeviceFound
//! [`Status::DeviceLost`]: crate::event::Status::DeviceLost
//! [`Status::MidiUnavailable`]: crate::event::Status::MidiUnavailable
//! [`DeviceInfo::error`]: crate::event::DeviceInfo::error

use crate::config::MidiSettings;
use crate::hub::{MidiControl, Tx};
use std::sync::mpsc::Receiver;

#[cfg(feature = "midi")]
mod device {
    use super::{MidiControl, MidiSettings, Receiver, Tx};
    use crate::clock::MidiClock;
    use crate::event::{DeviceInfo, Event, InputEvent, Status};
    use crate::message::{MidiMessage, device_keys, parse};
    use midir::{MidiInput, MidiInputConnection, MidiInputPort};
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant};

    /// How often the ports are listed.
    const POLL: Duration = Duration::from_secs(1);

    /// How often a missing MIDI service is looked for again.
    const RETRY: Duration = Duration::from_secs(5);

    struct Present {
        key: String,
        name: String,
        /// midir's identity of the port (ALSA's `client:port`, WinMM's
        /// device interface path, CoreMIDI's unique id).
        id: String,
        port: MidiInputPort,
    }

    /// One open device.
    struct Open {
        /// The id of the port it was opened on.
        id: String,
        /// The notes, buttons and pressures it is holding.
        held: Arc<Held>,
        /// Closed when dropped.
        connection: MidiInputConnection<()>,
    }

    /// What one device is holding, so that when it goes away (unplugged,
    /// switched off, MIDI turned off) it is let go rather than left on
    /// (D372, D1161): the note offs, the CC buttons' zeros, the pressures and
    /// the pitch wheel's return that can no longer arrive. midir's callback
    /// thread writes it and the worker reads it once the connection is
    /// closed, so no ordering between the two is needed.
    ///
    /// A CC says nothing about what sends it, and a fader's position must
    /// not fall to zero with its cable, so a CC is let go only when it has
    /// behaved as a button: one value above zero ever, which is 127 or came
    /// after a zero. Moving a fader sends more than one. A pitch bend is let
    /// go only from a wheel, which comes to rest at the exact centre after
    /// each use; motor faders send pitch bend too, and stay where they are.
    #[derive(Debug)]
    struct Held {
        /// Notes down, 16 channels of 128.
        notes: [AtomicU64; 32],
        /// Keys with pressure on them, likewise.
        key_pressure: [AtomicU64; 32],
        /// Channels with pressure on them, a bit each.
        channel_pressure: AtomicU64,
        /// What each controller has sent ([`Cc`]), 16 channels of 128.
        controllers: [AtomicU16; 2048],
        /// Each channel's pitch bend.
        bends: [Bend; 16],
        started: Instant,
    }

    /// One channel's pitch bend.
    #[derive(Debug)]
    struct Bend {
        value: AtomicU16,
        /// When it last moved, in milliseconds since the device opened.
        moved: AtomicU64,
        /// How often it has rested at the exact centre.
        rests: AtomicU16,
    }

    /// The pitch bend a wheel springs back to.
    const CENTRE: u16 = 8192;

    /// A bend that stays this long is at rest and not passing through.
    const REST_MS: u64 = 250;

    /// Rests at the centre that make it a wheel: a fader may stop there once.
    const WHEEL_RESTS: u16 = 2;

    /// What one controller has sent, packed in 16 bits.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct Cc {
        last: u8,
        /// The first value above zero.
        on: u8,
        /// It has sent zero.
        zero: bool,
        /// It has sent two different values above zero.
        swept: bool,
    }

    impl Cc {
        fn unpack(bits: u16) -> Self {
            Self {
                last: (bits & 0x7F) as u8,
                on: ((bits >> 7) & 0x7F) as u8,
                zero: bits & 0x4000 != 0,
                swept: bits & 0x8000 != 0,
            }
        }

        fn pack(self) -> u16 {
            u16::from(self.last)
                | (u16::from(self.on) << 7)
                | (u16::from(self.zero) << 14)
                | (u16::from(self.swept) << 15)
        }

        fn sent(mut self, value: u8) -> Self {
            self.last = value & 0x7F;
            if self.last == 0 {
                self.zero = true;
            } else if self.on == 0 {
                self.on = self.last;
            } else if self.on != self.last {
                self.swept = true;
            }
            self
        }

        /// A button that is down.
        fn held(self) -> bool {
            self.last != 0 && !self.swept && (self.zero || self.last == 127)
        }
    }

    impl Default for Held {
        fn default() -> Self {
            Self {
                notes: Default::default(),
                key_pressure: Default::default(),
                channel_pressure: AtomicU64::new(0),
                controllers: [const { AtomicU16::new(0) }; 2048],
                bends: std::array::from_fn(|_| Bend {
                    value: AtomicU16::new(CENTRE),
                    moved: AtomicU64::new(0),
                    rests: AtomicU16::new(0),
                }),
                started: Instant::now(),
            }
        }
    }

    impl Held {
        /// The word and bit for a note on a channel.
        fn slot(channel: u8, note: u8) -> (usize, u64) {
            let index = Self::index(channel, note);
            (index / 64, 1 << (index % 64))
        }

        /// A note's or controller's place among 16 channels of 128.
        fn index(channel: u8, number: u8) -> usize {
            usize::from(channel & 0x0F) * 128 + usize::from(number & 0x7F)
        }

        fn mark(words: &[AtomicU64; 32], channel: u8, note: u8, down: bool) {
            let (word, bit) = Self::slot(channel, note);
            if let Some(bits) = words.get(word) {
                if down {
                    bits.fetch_or(bit, Ordering::Relaxed);
                } else {
                    bits.fetch_and(!bit, Ordering::Relaxed);
                }
            }
        }

        /// Notes a message from the device.
        fn track(&self, message: MidiMessage) {
            let at = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
            self.track_at(message, at);
        }

        /// [`Self::track`], `at` milliseconds after the device opened.
        fn track_at(&self, message: MidiMessage, at: u64) {
            match message {
                MidiMessage::NoteOn { channel, note, .. } => {
                    Self::mark(&self.notes, channel, note, true);
                }
                MidiMessage::NoteOff { channel, note } => {
                    Self::mark(&self.notes, channel, note, false);
                }
                MidiMessage::KeyPressure {
                    channel,
                    note,
                    value,
                } => Self::mark(&self.key_pressure, channel, note, value != 0),
                MidiMessage::ChannelPressure { channel, value } => {
                    let bit = 1_u64 << (channel & 0x0F);
                    if value != 0 {
                        self.channel_pressure.fetch_or(bit, Ordering::Relaxed);
                    } else {
                        self.channel_pressure.fetch_and(!bit, Ordering::Relaxed);
                    }
                }
                MidiMessage::ControlChange {
                    channel,
                    controller,
                    value,
                } => {
                    if let Some(bits) = self.controllers.get(Self::index(channel, controller)) {
                        let cc = Cc::unpack(bits.load(Ordering::Relaxed)).sent(value);
                        bits.store(cc.pack(), Ordering::Relaxed);
                    }
                }
                MidiMessage::PitchBend { channel, value } => {
                    if let Some(bend) = self.bends.get(usize::from(channel & 0x0F)) {
                        let before = bend.value.swap(value, Ordering::Relaxed);
                        let since = bend.moved.swap(at, Ordering::Relaxed);
                        // The first message says nothing about a rest.
                        if before == CENTRE && since != 0 && at.saturating_sub(since) >= REST_MS {
                            bend.rests.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                MidiMessage::ProgramChange { .. } | MidiMessage::ControlDelta { .. } => {}
            }
        }

        /// The (channel, number) of every bit set in `words`, clearing them.
        fn take(words: &[AtomicU64; 32], mut each: impl FnMut(u8, u8)) {
            for (word, bits) in words.iter().enumerate() {
                let mut down = bits.swap(0, Ordering::Relaxed);
                while down != 0 {
                    let index = word * 64 + down.trailing_zeros() as usize;
                    down &= down - 1;
                    if let Some((channel, number)) = Self::place(index) {
                        each(channel, number);
                    }
                }
            }
        }

        /// The channel and number at `index` ([`Self::index`]).
        fn place(index: usize) -> Option<(u8, u8)> {
            Some((
                u8::try_from(index / 128).ok()?,
                u8::try_from(index % 128).ok()?,
            ))
        }

        /// The message that lets go of each thing still held, which then is
        /// not.
        fn release(&self, mut each: impl FnMut(MidiMessage)) {
            Self::take(&self.notes, |channel, note| {
                each(MidiMessage::NoteOff { channel, note });
            });
            Self::take(&self.key_pressure, |channel, note| {
                each(MidiMessage::KeyPressure {
                    channel,
                    note,
                    value: 0,
                });
            });
            let pressed = self.channel_pressure.swap(0, Ordering::Relaxed);
            for channel in (0..16_u8).filter(|channel| pressed & (1 << channel) != 0) {
                each(MidiMessage::ChannelPressure { channel, value: 0 });
            }
            for (index, bits) in self.controllers.iter().enumerate() {
                let held = Cc::unpack(bits.swap(0, Ordering::Relaxed)).held();
                if held && let Some((channel, controller)) = Self::place(index) {
                    each(MidiMessage::ControlChange {
                        channel,
                        controller,
                        value: 0,
                    });
                }
            }
            for (channel, bend) in (0..16_u8).zip(&self.bends) {
                let away = bend.value.swap(CENTRE, Ordering::Relaxed) != CENTRE;
                let wheel = bend.rests.swap(0, Ordering::Relaxed) >= WHEEL_RESTS;
                if away && wheel {
                    each(MidiMessage::PitchBend {
                        channel,
                        value: CENTRE,
                    });
                }
            }
        }
    }

    struct Worker {
        tx: Tx,
        clock: MidiClock,
        settings: MidiSettings,
        scanner: Option<MidiInput>,
        /// Each open device by key.
        open: HashMap<String, Open>,
        /// Devices that would not open, by key: the port tried, and why.
        failed: HashMap<String, (String, String)>,
        published: Option<Vec<DeviceInfo>>,
        unavailable: Option<String>,
        next_retry: Instant,
    }

    pub(super) fn run(
        commands: &Receiver<MidiControl>,
        tx: &Tx,
        clock: MidiClock,
        settings: MidiSettings,
    ) {
        let mut worker = Worker {
            tx: tx.clone(),
            clock,
            settings,
            scanner: None,
            open: HashMap::new(),
            failed: HashMap::new(),
            published: None,
            unavailable: None,
            next_retry: Instant::now(),
        };
        loop {
            worker.scan();
            match commands.recv_timeout(POLL) {
                Ok(MidiControl::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(MidiControl::Settings(settings)) => worker.settings = settings,
                Ok(MidiControl::Rescan) => worker.failed.clear(),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    impl Worker {
        fn scan(&mut self) {
            if !self.settings.enabled {
                self.close_all();
                self.publish(Vec::new());
                return;
            }
            if self.scanner.is_none() {
                if Instant::now() < self.next_retry {
                    return;
                }
                match MidiInput::new("strobe-scan") {
                    Ok(scanner) => {
                        self.scanner = Some(scanner);
                        self.unavailable = None;
                    }
                    Err(error) => {
                        self.next_retry = Instant::now() + RETRY;
                        let message = format!("no MIDI service: {error}");
                        if self.unavailable.as_deref() != Some(message.as_str()) {
                            self.tx.status(Status::MidiUnavailable(message.clone()));
                            self.unavailable = Some(message);
                        }
                        return;
                    }
                }
            }
            let present = self.list();
            // Owned, so a device can be closed while it is consulted.
            let disabled: HashSet<String> =
                self.settings.disabled_devices.iter().cloned().collect();

            let listed: Vec<(&str, &str)> = present
                .iter()
                .map(|p| (p.key.as_str(), p.id.as_str()))
                .collect();
            let gone = stale(
                self.open
                    .iter()
                    .map(|(key, open)| (key.as_str(), open.id.as_str())),
                &listed,
            );
            for key in gone {
                self.close(&key);
                log::info!("MIDI device lost: {key}");
                self.tx.status(Status::DeviceLost(key));
            }
            // A failure is for one port: the same key on another port (a
            // replug, a twin unplugged) is tried again.
            self.failed
                .retain(|key, (id, _)| listed.iter().any(|(k, i)| k == key && i == id));

            for device in &present {
                if disabled.contains(device.key.as_str()) {
                    self.close(&device.key);
                    continue;
                }
                if self.open.contains_key(&device.key) || self.failed.contains_key(&device.key) {
                    continue;
                }
                let held = Arc::new(Held::default());
                match self.connect(device, Arc::clone(&held)) {
                    Ok(connection) => {
                        log::info!("MIDI device opened: {} ({})", device.key, device.name);
                        let open = Open {
                            id: device.id.clone(),
                            held,
                            connection,
                        };
                        self.open.insert(device.key.clone(), open);
                        self.tx.status(Status::DeviceFound(device.key.clone()));
                    }
                    Err(error) => {
                        log::warn!("MIDI device {} could not be opened: {error}", device.name);
                        self.failed
                            .insert(device.key.clone(), (device.id.clone(), error));
                    }
                }
            }

            let infos = present
                .iter()
                .map(|p| DeviceInfo {
                    key: p.key.clone(),
                    name: p.name.clone(),
                    connected: self.open.contains_key(&p.key),
                    disabled: disabled.contains(p.key.as_str()),
                    error: self.failed.get(&p.key).map(|(_, why)| why.clone()),
                })
                .collect();
            self.publish(infos);
        }

        /// The ports now, with unique keys.
        fn list(&mut self) -> Vec<Present> {
            let Some(scanner) = self.scanner.as_ref() else {
                return Vec::new();
            };
            let ports = scanner.ports();
            let names: Vec<String> = ports
                .iter()
                .map(|port| scanner.port_name(port).unwrap_or_default())
                .collect();
            let keys = device_keys(names.iter().map(String::as_str));
            ports
                .into_iter()
                .zip(names)
                .zip(keys)
                .map(|((port, name), key)| Present {
                    key,
                    name,
                    id: port.id(),
                    port,
                })
                .collect()
        }

        fn connect(
            &self,
            device: &Present,
            held: Arc<Held>,
        ) -> Result<MidiInputConnection<()>, String> {
            let mut input = MidiInput::new("strobe-in").map_err(|e| e.to_string())?;
            // midir drops the timing clock unless asked (P-20); system
            // exclusive and active sensing stay dropped.
            input.ignore(midir::Ignore::SysexAndActiveSense);
            let tx = self.tx.clone();
            let clock = self.clock.clone();
            let key: Arc<str> = Arc::from(device.key.as_str());
            input
                .connect(
                    &device.port,
                    "strobe-input",
                    move |_timestamp, bytes, ()| {
                        // Clock, start, continue and stop are not messages
                        // for the queue (D915): the tempo tracker takes them.
                        if let Some(&status) = bytes.first()
                            && status >= 0xF8
                        {
                            clock.byte(&key, status, Instant::now());
                            return;
                        }
                        if let [crate::clock::SONG_POSITION, lsb, msb] = *bytes {
                            clock.song_position(&key, lsb, msb);
                            return;
                        }
                        if let Some(message) = parse(bytes) {
                            held.track(message);
                            tx.send(Event::Input(InputEvent::Midi {
                                device: Arc::clone(&key),
                                message,
                            }));
                        }
                    },
                    (),
                )
                .map_err(|e| e.to_string())
        }

        /// Closes `key`'s connection, if it is open, and lets go of what it
        /// was holding ([`Held`]): what would have ended a flash or a held
        /// pad can no longer arrive (D372, D1161).
        fn close(&mut self, key: &str) {
            let Some(open) = self.open.remove(key) else {
                return;
            };
            drop(open.connection);
            self.clock.forget(key);
            let device: Arc<str> = Arc::from(key);
            open.held
                .release(|message| self.tx.release(&device, message));
        }

        fn close_all(&mut self) {
            let keys: Vec<String> = self.open.keys().cloned().collect();
            for key in keys {
                self.close(&key);
                self.tx.status(Status::DeviceLost(key));
            }
            self.failed.clear();
        }

        fn publish(&mut self, infos: Vec<DeviceInfo>) {
            if self.published.as_ref() != Some(&infos) {
                self.published = Some(infos.clone());
                self.tx.status(Status::Devices(infos));
            }
        }
    }

    /// The keys of `open` connections, as (key, port id), that must be
    /// closed because of what is `listed` now: the key is gone, or a
    /// different port has it. A key names a device by its port name
    /// ([`crate::message::device_keys`]), so it moves: of two devices with one
    /// name, the second is `#2` until the first is unplugged and then has
    /// the plain key, and a replug the one-second poll did not see comes back
    /// on another port. Keeping the connection by key alone left the dead
    /// one in place and closed the live one.
    fn stale<'a>(
        open: impl IntoIterator<Item = (&'a str, &'a str)>,
        listed: &[(&str, &str)],
    ) -> Vec<String> {
        open.into_iter()
            .filter(|(key, id)| !listed.iter().any(|(k, i)| k == key && i == id))
            .map(|(key, _)| key.to_string())
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::{Held, stale};
        use crate::message::{MidiMessage, parse};

        #[test]
        fn the_notes_a_device_holds_are_let_go_when_it_closes() {
            let held = Held::default();
            // A pad held on channel 10, another pressed and released, a
            // key held on channel 16 at the top note, and a fader.
            let session: [&[u8]; 6] = [
                &[0x99, 36, 100],
                &[0x99, 37, 90],
                &[0x89, 37, 0],
                &[0x9F, 127, 1],
                &[0x99, 38, 1],
                &[0x99, 38, 0],
            ];
            for bytes in session {
                if let Some(message) = parse(bytes) {
                    held.track(message);
                }
            }
            held.track(MidiMessage::ControlChange {
                channel: 0,
                controller: 7,
                value: 64,
            });
            let mut released = Vec::new();
            held.release(|message| released.push(message));
            assert_eq!(
                released,
                vec![
                    MidiMessage::NoteOff {
                        channel: 9,
                        note: 36
                    },
                    MidiMessage::NoteOff {
                        channel: 15,
                        note: 127
                    },
                ],
                "only what is still down, a velocity-0 note on counting as a release"
            );
            let mut again = Vec::new();
            held.release(|message| again.push(message));
            assert!(again.is_empty(), "released once: {again:?}");
        }

        #[test]
        fn a_momentary_pad_held_on_a_device_that_goes_away_is_let_go() -> anyhow::Result<()> {
            use crate::engine::{Banks, Engine};
            use crate::event::{InputEvent, Source};
            use crate::mapping::{ButtonMode, Mapping};
            use crate::target::Target;
            use std::sync::Arc;
            use strobe_scene::control::{ControlBank, ControlDef};
            use strobe_scene::json::RawControl;

            let raw: RawControl = serde_json::from_str(r#"{ "NAME": "on", "TYPE": "toggle" }"#)?;
            let mut scene = ControlBank::new(vec![ControlDef::from_raw(&raw)?])?;
            let mut engine = Engine::default();
            let pad = Source::MidiNote {
                device: Some("pad".into()),
                channel: 10,
                note: 36,
            };
            let mut mapping = Mapping::new(pad, Target::control("on"));
            mapping.button = ButtonMode::Momentary;
            engine.mappings.push(mapping);
            let held = Held::default();
            let mut feed = |message: MidiMessage, scene: &mut ControlBank| -> anyhow::Result<f32> {
                let event = InputEvent::Midi {
                    device: Arc::from("pad"),
                    message,
                };
                let (source, signal) =
                    Source::of(&event).ok_or_else(|| anyhow::anyhow!("a source"))?;
                let mut banks = Banks {
                    scene: Some(scene),
                    meta: None,
                };
                engine.handle(&source, signal, &mut banks, &mut Vec::new());
                Ok(banks
                    .scene
                    .and_then(|bank| bank.target(0).map(|v| v[0]))
                    .unwrap_or(-1.0))
            };
            let press = parse(&[0x99, 36, 100]).ok_or_else(|| anyhow::anyhow!("parse"))?;
            held.track(press);
            assert!(
                (feed(press, &mut scene)? - 1.0).abs() < 1e-6,
                "on while the pad is held"
            );
            // The cable is pulled: no note off will ever come. Closing the
            // connection sends the ones the device still owed.
            let mut owed = Vec::new();
            held.release(|message| owed.push(message));
            let mut last = 1.0;
            for message in owed {
                last = feed(message, &mut scene)?;
            }
            assert!(last.abs() < 1e-6, "let go: {last}");
            Ok(())
        }

        /// Plays `bytes` from one device, a millisecond apart, and returns
        /// what is let go when it is unplugged.
        fn owed(bytes: &[&[u8]]) -> Vec<MidiMessage> {
            let held = Held::default();
            for (at, message) in (1..).zip(bytes.iter().filter_map(|b| parse(b))) {
                held.track_at(message, at);
            }
            let mut owed = Vec::new();
            held.release(|message| owed.push(message));
            owed
        }

        #[test]
        fn a_cc_button_held_at_the_unplug_is_let_go_and_a_fader_stays() {
            let off = |channel, controller| MidiMessage::ControlChange {
                channel,
                controller,
                value: 0,
            };
            assert_eq!(
                owed(&[&[0xB0, 20, 127]]),
                vec![off(0, 20)],
                "a button pressed for the first time"
            );
            assert_eq!(
                owed(&[&[0xB3, 20, 100], &[0xB3, 20, 0], &[0xB3, 20, 100]]),
                vec![off(3, 20)],
                "one whose on value is not 127"
            );
            assert!(
                owed(&[&[0xB0, 20, 127], &[0xB0, 20, 0]]).is_empty(),
                "a button that is up"
            );
            assert!(
                owed(&[&[0xB0, 7, 0], &[0xB0, 7, 50], &[0xB0, 7, 127]]).is_empty(),
                "a fader pushed to the top rests there"
            );
            assert!(
                owed(&[&[0xB0, 7, 65]]).is_empty(),
                "a fader nudged once, about which nothing is known"
            );
        }

        #[test]
        fn pressure_is_let_go_at_the_unplug() {
            assert_eq!(
                owed(&[
                    &[0xD2, 90],
                    &[0xA5, 40, 70],
                    &[0xA5, 41, 70],
                    &[0xA5, 41, 0]
                ]),
                vec![
                    MidiMessage::KeyPressure {
                        channel: 5,
                        note: 40,
                        value: 0
                    },
                    MidiMessage::ChannelPressure {
                        channel: 2,
                        value: 0
                    },
                ],
                "nothing presses a pad that is not there"
            );
        }

        #[test]
        fn a_pitch_wheel_returns_to_centre_at_the_unplug_and_a_motor_fader_stays() {
            let bend = |value| MidiMessage::PitchBend { channel: 1, value };
            let after = |moves: &[(u16, u64)]| {
                let held = Held::default();
                for (value, at) in moves {
                    held.track_at(bend(*value), *at);
                }
                let mut owed = Vec::new();
                held.release(|message| owed.push(message));
                owed
            };
            // Bent and let go twice, then held down.
            let wheel = [
                (12_000, 10),
                (8192, 50),
                (3000, 2000),
                (8192, 2100),
                (16_383, 9000),
            ];
            assert_eq!(after(&wheel), vec![bend(8192)], "the wheel springs back");
            assert!(
                after(&[(12_000, 10), (8192, 20), (3000, 30), (8192, 40), (100, 50)]).is_empty(),
                "a fader passing the centre is not at rest there"
            );
            assert!(after(&[(12_000, 10)]).is_empty(), "nothing is known yet");
        }

        /// A flash on a CC button: `held` true lets go at the unplug.
        #[test]
        fn a_flash_on_a_cc_button_does_not_stay_on_after_the_unplug() -> anyhow::Result<()> {
            use crate::engine::{Banks, Engine};
            use crate::event::{Event, InputEvent, Source};
            use crate::hub::Tx;
            use crate::mapping::{ButtonMode, Mapping};
            use crate::target::Target;
            use std::sync::Arc;
            use strobe_scene::control::{ControlBank, ControlDef};
            use strobe_scene::json::RawControl;

            let raw: RawControl = serde_json::from_str(r#"{ "NAME": "on", "TYPE": "toggle" }"#)?;
            let mut scene = ControlBank::new(vec![ControlDef::from_raw(&raw)?])?;
            let mut engine = Engine::default();
            let button = Source::MidiCc {
                device: Some("pad".into()),
                channel: 1,
                controller: 20,
            };
            let mut mapping = Mapping::new(button, Target::control("on"));
            mapping.button = ButtonMode::Momentary;
            engine.mappings.push(mapping);
            let mut on = |event: Event| -> anyhow::Result<bool> {
                let Event::Input(event) = event else {
                    anyhow::bail!("not an input: {event:?}");
                };
                let (source, signal) =
                    Source::of(&event).ok_or_else(|| anyhow::anyhow!("a source"))?;
                let mut banks = Banks {
                    scene: Some(&mut scene),
                    meta: None,
                };
                engine.handle(&source, signal, &mut banks, &mut Vec::new());
                Ok(scene.target(0).is_some_and(|v| v[0] > 0.5))
            };
            let press = parse(&[0xB0, 20, 127]).ok_or_else(|| anyhow::anyhow!("parse"))?;
            let device: Arc<str> = Arc::from("pad");
            let held = Held::default();
            held.track(press);
            assert!(
                on(Event::Input(InputEvent::Midi {
                    device: Arc::clone(&device),
                    message: press,
                }))?,
                "on while the button is down"
            );
            let (tx, events) = Tx::detached(8);
            held.release(|message| tx.release(&device, message));
            let event = events.try_recv()?;
            assert!(!on(event)?, "and off once its device is gone");
            Ok(())
        }

        fn sorted(mut keys: Vec<String>) -> Vec<String> {
            keys.sort();
            keys
        }

        #[test]
        fn unplugging_one_of_two_identical_devices_keeps_the_other_working() {
            // Two nanoKONTROL2s on ALSA: the first keeps the plain key, the
            // second is "#2". Unplug the first: the second now has the
            // plain key, on its own port.
            let open = [("nanoKONTROL2", "20:0"), ("nanoKONTROL2 #2", "24:0")];
            let listed = [("nanoKONTROL2", "24:0")];
            assert_eq!(
                sorted(stale(open, &listed)),
                vec!["nanoKONTROL2".to_string(), "nanoKONTROL2 #2".to_string()],
                "the dead first connection and the second's old key both close, \
                 so the device still plugged in is opened again under its new key"
            );
        }

        #[test]
        fn a_device_back_on_another_port_is_reopened() {
            assert_eq!(
                stale([("Launchpad", "20:0")], &[("Launchpad", "28:0")]),
                vec!["Launchpad".to_string()],
                "a replug the one-second poll did not see"
            );
        }

        #[test]
        fn a_device_on_the_same_port_is_left_alone_and_a_vanished_one_closes() {
            assert!(
                stale([("Launchpad", "20:0")], &[("Launchpad", "20:0")]).is_empty(),
                "nothing changed"
            );
            assert_eq!(
                stale([("Launchpad", "20:0")], &[]),
                vec!["Launchpad".to_string()],
                "unplugged"
            );
        }
    }
}

/// The MIDI input and output port names the system lists now, for
/// `--diagnose` (R-14): `(inputs, outputs)`, or why the MIDI service cannot
/// be asked. One scan, no connection opened; it can block in a bad driver, so
/// a caller that must exit puts it under a deadline.
#[cfg(feature = "midi")]
pub fn list_ports() -> Result<(Vec<String>, Vec<String>), String> {
    let input = midir::MidiInput::new("strobe-diagnose-in").map_err(|e| e.to_string())?;
    let inputs = input
        .ports()
        .iter()
        .map(|port| input.port_name(port).unwrap_or_default())
        .collect();
    let output = midir::MidiOutput::new("strobe-diagnose-out").map_err(|e| e.to_string())?;
    let outputs = output
        .ports()
        .iter()
        .map(|port| output.port_name(port).unwrap_or_default())
        .collect();
    Ok((inputs, outputs))
}

/// Without the `midi` feature there is nothing to list.
#[cfg(not(feature = "midi"))]
pub fn list_ports() -> Result<(Vec<String>, Vec<String>), String> {
    Err("this build has no MIDI support (the `midi` feature is off)".to_string())
}

/// Runs the MIDI worker until told to shut down.
#[cfg(feature = "midi")]
pub(crate) fn run(
    commands: &Receiver<MidiControl>,
    tx: &Tx,
    clock: crate::clock::MidiClock,
    settings: MidiSettings,
) {
    device::run(commands, tx, clock, settings);
}

/// Without the `midi` feature: say so once, then wait to be stopped.
#[cfg(not(feature = "midi"))]
pub(crate) fn run(
    commands: &Receiver<MidiControl>,
    tx: &Tx,
    _clock: crate::clock::MidiClock,
    _settings: MidiSettings,
) {
    tx.status(crate::event::Status::MidiUnavailable(
        "this build has no MIDI support (the `midi` feature is off)".to_string(),
    ));
    while let Ok(command) = commands.recv() {
        if let MidiControl::Shutdown = command {
            return;
        }
    }
}

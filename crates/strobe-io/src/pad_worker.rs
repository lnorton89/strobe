// ============================================================================
// Module:       strobe_io::pad_worker
// Description:  The game controller worker thread: waits for what the pads
//               do, names them so a replug keeps its mappings, and lets go
//               of what a pad held when it is unplugged.
//
// Dependencies: gilrs (feature `gamepad`, Windows and macOS); crate::{hub,
//               gamepad, event, config}
// ============================================================================

//! The game controller worker (D1320, D1323).
//!
//! The worker owns a [`Driver`], which on Windows and macOS is gilrs and in
//! a test is a script, and sleeps in it until a pad does something. Nothing
//! it waits for can hold up a frame: like the MIDI worker it only ever
//! writes to the hub's bounded queues.
//!
//! - **Plugging in and out** needs no polling here: the driver says so. A
//!   pad that goes away lets go of everything it held, then is reported lost
//!   ([`Status::PadLost`]); one that comes back gets the **key** it had, so
//!   the mappings that name it work again with no action.
//! - **Keys** are the pad's name, with ` #2` and so on for a second one of
//!   the same name, as MIDI devices have. A pad in a socket the driver knows
//!   gets the key it had there; any other takes the first free one.
//! - **Off** means the driver is dropped, and with it gilrs's own thread.
//!
//! Without the `gamepad` feature, or on Linux (where gilrs links libudev,
//! D1320), there is no driver and the worker says so once.
//!
//! [`Status::PadLost`]: crate::event::Status::PadLost

use crate::config::PadSettings;
use crate::event::{DeviceInfo, Event, InputEvent, Status};
use crate::gamepad::{Held, PadAxis, PadButton};
use crate::hub::Tx;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

/// The longest the worker waits for a pad before it looks at its commands.
const WAIT: Duration = Duration::from_millis(50);

/// How long after a driver would not start it is tried again.
const RETRY: Duration = Duration::from_secs(5);

/// A command for the worker.
pub(crate) enum PadControl {
    /// New settings.
    Settings(PadSettings),
    /// Exit.
    Shutdown,
}

/// Something a driver saw. `pad` is the driver's own number for the pad,
/// the same again when one comes back to the same place.
#[derive(Clone, Debug, PartialEq)]
pub enum DriverEvent {
    /// A pad is there.
    Connected {
        /// Which.
        pad: usize,
        /// What it calls itself.
        name: String,
    },
    /// A pad went away.
    Disconnected {
        /// Which.
        pad: usize,
    },
    /// A stick or trigger is at `value`.
    Axis {
        /// Which pad.
        pad: usize,
        /// Which axis.
        axis: PadAxis,
        /// `-1..=1`, or `0..=1` for a trigger.
        value: f32,
    },
    /// A button went down or up.
    Button {
        /// Which pad.
        pad: usize,
        /// Which button.
        button: PadButton,
        /// It is down.
        down: bool,
    },
}

/// Where the pads' events come from.
pub trait Driver {
    /// The next event, waiting at most `wait` for one. A pad that is there
    /// from the start is reported as connected first.
    fn next(&mut self, wait: Duration) -> Option<DriverEvent>;
}

/// Starts a driver, on the worker's own thread; the reason when it cannot.
pub type DriverFactory = Box<dyn FnMut() -> Result<Box<dyn Driver>, String> + Send>;

/// One pad.
struct Pad {
    id: usize,
    /// The key mappings use, kept while it is away.
    key: Arc<str>,
    name: String,
    held: Held,
    connected: bool,
}

/// The pads seen since the worker started.
struct Pads {
    tx: Tx,
    settings: PadSettings,
    pads: Vec<Pad>,
    published: Option<Vec<DeviceInfo>>,
}

impl Pads {
    fn new(tx: Tx, settings: PadSettings) -> Self {
        Self {
            tx,
            settings,
            pads: Vec::new(),
            published: None,
        }
    }

    fn disabled(&self, key: &str) -> bool {
        self.settings.disabled_devices.iter().any(|k| k == key)
    }

    /// The key for pad `id` calling itself `name`: the one it had, if no pad
    /// that is there now holds it, or the first free one of that name.
    fn key_for(&self, id: usize, name: &str) -> Arc<str> {
        let taken = |key: &str| self.pads.iter().any(|p| p.connected && *p.key == *key);
        if let Some(had) = self.pads.iter().find(|p| p.id == id && p.name == name)
            && !taken(&had.key)
        {
            return Arc::clone(&had.key);
        }
        let mut key = name.to_string();
        let mut count = 1;
        while taken(&key) {
            count += 1;
            key = format!("{name} #{count}");
        }
        Arc::from(key)
    }

    fn connect(&mut self, id: usize, name: &str) {
        if self.pads.iter().any(|p| p.id == id && p.connected) {
            return;
        }
        let name = match name.trim() {
            "" => "Game controller",
            name => name,
        };
        let key = self.key_for(id, name);
        self.pads.retain(|p| p.id != id);
        self.pads.push(Pad {
            id,
            key: Arc::clone(&key),
            name: name.to_string(),
            held: Held::default(),
            connected: true,
        });
        if !self.disabled(&key) {
            self.tx.status(Status::PadFound(key.to_string()));
        }
        self.publish();
    }

    /// Lets go of what pad `at` holds, ahead of anything still waiting.
    fn let_go(&mut self, at: usize) {
        let Some(pad) = self.pads.get_mut(at) else {
            return;
        };
        let (tx, key) = (&self.tx, &pad.key);
        pad.held.release(|message| tx.release_pad(key, message));
    }

    fn disconnect(&mut self, at: usize) {
        self.let_go(at);
        let Some(pad) = self.pads.get_mut(at) else {
            return;
        };
        pad.connected = false;
        let key = Arc::clone(&pad.key);
        if !self.disabled(&key) {
            self.tx.status(Status::PadLost(key.to_string()));
        }
        self.publish();
    }

    /// Every pad is gone: the driver was stopped.
    fn disconnect_all(&mut self) {
        for at in 0..self.pads.len() {
            if self.pads.get(at).is_some_and(|p| p.connected) {
                self.disconnect(at);
            }
        }
        self.publish();
    }

    fn handle(&mut self, event: DriverEvent) {
        match event {
            DriverEvent::Connected { pad, name } => self.connect(pad, &name),
            DriverEvent::Disconnected { pad } => {
                if let Some(at) = self.pads.iter().position(|p| p.id == pad && p.connected) {
                    self.disconnect(at);
                }
            }
            DriverEvent::Axis { pad, axis, value } => {
                self.said(pad, |held| held.axis(axis, value));
            }
            DriverEvent::Button { pad, button, down } => {
                self.said(pad, |held| held.button(button, down));
            }
        }
    }

    /// Passes on what pad `id` did, unless it is switched off or it was
    /// nothing.
    fn said(
        &mut self,
        id: usize,
        what: impl FnOnce(&mut Held) -> Option<crate::gamepad::PadMessage>,
    ) {
        let disabled = &self.settings.disabled_devices;
        let Some(pad) = self
            .pads
            .iter_mut()
            .find(|p| p.id == id && p.connected && !disabled.iter().any(|k| **k == *p.key))
        else {
            return;
        };
        if let Some(message) = what(&mut pad.held) {
            self.tx.send(Event::Input(InputEvent::Pad {
                device: Arc::clone(&pad.key),
                message,
            }));
        }
    }

    fn apply(&mut self, settings: PadSettings) {
        self.settings = settings;
        for at in 0..self.pads.len() {
            if self.pads.get(at).is_some_and(|p| self.disabled(&p.key)) {
                self.let_go(at);
            }
        }
        self.publish();
    }

    fn publish(&mut self) {
        let infos: Vec<DeviceInfo> = self
            .pads
            .iter()
            .filter(|p| p.connected)
            .map(|p| {
                let disabled = self.disabled(&p.key);
                DeviceInfo {
                    key: p.key.to_string(),
                    name: p.name.clone(),
                    connected: !disabled,
                    disabled,
                    error: None,
                }
            })
            .collect();
        if self.published.as_ref() != Some(&infos) {
            self.published = Some(infos.clone());
            self.tx.status(Status::Pads(infos));
        }
    }
}

/// Runs the worker until told to shut down.
pub(crate) fn run(
    commands: &Receiver<PadControl>,
    tx: &Tx,
    settings: PadSettings,
    mut start: DriverFactory,
) {
    let mut pads = Pads::new(tx.clone(), settings);
    let mut driver: Option<Box<dyn Driver>> = None;
    let mut told: Option<String> = None;
    loop {
        if !pads.settings.enabled {
            if driver.take().is_some() {
                pads.disconnect_all();
            }
            // Nothing to wait for but a command.
            match commands.recv() {
                Ok(PadControl::Settings(settings)) => pads.apply(settings),
                Ok(PadControl::Shutdown) | Err(_) => return,
            }
            continue;
        }
        let Some(running) = driver.as_mut() else {
            match start() {
                Ok(started) => {
                    driver = Some(started);
                    told = None;
                    // An empty list says that pads work and none is there.
                    pads.published = None;
                    pads.publish();
                }
                Err(why) => {
                    if told.as_ref() != Some(&why) {
                        tx.status(Status::PadsUnavailable(why.clone()));
                        told = Some(why);
                    }
                    match commands.recv_timeout(RETRY) {
                        Ok(PadControl::Settings(settings)) => pads.apply(settings),
                        Ok(PadControl::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                }
            }
            continue;
        };
        if let Some(event) = running.next(WAIT) {
            pads.handle(event);
        }
        match commands.try_recv() {
            Ok(PadControl::Settings(settings)) => pads.apply(settings),
            Ok(PadControl::Shutdown) | Err(TryRecvError::Disconnected) => return,
            Err(TryRecvError::Empty) => {}
        }
    }
}

/// The driver this build has.
#[cfg(all(feature = "gamepad", any(windows, target_os = "macos")))]
pub(crate) fn system() -> DriverFactory {
    Box::new(|| Ok(Box::new(device::Gilrs::start()?)))
}

/// Without a driver: the reason, which the worker says once.
#[cfg(not(all(feature = "gamepad", any(windows, target_os = "macos"))))]
pub(crate) fn system() -> DriverFactory {
    let why = if cfg!(feature = "gamepad") {
        "game controllers are not supported on this system yet"
    } else {
        "this build has no game controller support (the `gamepad` feature is off)"
    };
    Box::new(move || Err(why.to_string()))
}

#[cfg(all(feature = "gamepad", any(windows, target_os = "macos")))]
mod device {
    use super::{Driver, DriverEvent};
    use crate::gamepad::{PadAxis, PadButton};
    use gilrs::ev::filter::axis_dpad_to_button;
    use gilrs::{Axis, Button, Event, EventType, Filter, GilrsBuilder};
    use std::collections::VecDeque;
    use std::time::{Duration, Instant};

    /// gilrs: Windows.Gaming.Input on Windows, IOKit on macOS.
    pub(super) struct Gilrs {
        gilrs: gilrs::Gilrs,
        /// The pads that were there when it started.
        present: VecDeque<DriverEvent>,
    }

    impl Gilrs {
        pub(super) fn start() -> Result<Self, String> {
            // Its own filters are left out: the dead zone is each mapping's
            // (D1321). The one kept, below, turns a D-pad that reports as
            // two axes into its four buttons, and needs the state updated by
            // hand after it.
            let gilrs = GilrsBuilder::new()
                .with_default_filters(false)
                .set_update_state(false)
                .with_force_feedback(false)
                .build()
                .map_err(|error| format!("no game controller service: {error}"))?;
            let present = gilrs
                .gamepads()
                .map(|(id, pad)| DriverEvent::Connected {
                    pad: id.into(),
                    name: pad.name().to_string(),
                })
                .collect();
            Ok(Self { gilrs, present })
        }
    }

    impl Driver for Gilrs {
        fn next(&mut self, wait: Duration) -> Option<DriverEvent> {
            if let Some(event) = self.present.pop_front() {
                return Some(event);
            }
            let until = Instant::now() + wait;
            loop {
                let left = until.saturating_duration_since(Instant::now());
                let event = self
                    .gilrs
                    .next_event_blocking(Some(left))
                    .filter_ev(&axis_dpad_to_button, &mut self.gilrs);
                if let Some(event) = event {
                    self.gilrs.update(&event);
                    if let Some(ours) = self.translate(event) {
                        return Some(ours);
                    }
                }
                if left.is_zero() {
                    return None;
                }
            }
        }
    }

    impl Gilrs {
        fn translate(&self, event: Event) -> Option<DriverEvent> {
            let pad = event.id.into();
            match event.event {
                EventType::Connected => Some(DriverEvent::Connected {
                    pad,
                    name: self.gilrs.gamepad(event.id).name().to_string(),
                }),
                EventType::Disconnected => Some(DriverEvent::Disconnected { pad }),
                EventType::AxisChanged(axis, value, _) => {
                    axis_of(axis).map(|axis| DriverEvent::Axis { pad, axis, value })
                }
                // Every press and release comes with one of these, and a
                // trigger's travel only as these.
                EventType::ButtonChanged(button, value, _) => {
                    if button == Button::LeftTrigger2 {
                        let axis = PadAxis::LeftTrigger;
                        return Some(DriverEvent::Axis { pad, axis, value });
                    }
                    if button == Button::RightTrigger2 {
                        let axis = PadAxis::RightTrigger;
                        return Some(DriverEvent::Axis { pad, axis, value });
                    }
                    button_of(button).map(|button| DriverEvent::Button {
                        pad,
                        button,
                        down: value >= 0.5,
                    })
                }
                // Said by `ButtonChanged`, or nothing a mapping can use; the
                // enum is non-exhaustive, so the rest cannot be named.
                EventType::ButtonPressed(..)
                | EventType::ButtonRepeated(..)
                | EventType::ButtonReleased(..)
                | EventType::Dropped
                | EventType::ForceFeedbackEffectCompleted
                | _ => None,
            }
        }
    }

    fn axis_of(axis: Axis) -> Option<PadAxis> {
        match axis {
            Axis::LeftStickX => Some(PadAxis::LeftX),
            Axis::LeftStickY => Some(PadAxis::LeftY),
            Axis::RightStickX => Some(PadAxis::RightX),
            Axis::RightStickY => Some(PadAxis::RightY),
            Axis::LeftZ | Axis::RightZ | Axis::DPadX | Axis::DPadY | Axis::Unknown => None,
        }
    }

    fn button_of(button: Button) -> Option<PadButton> {
        match button {
            Button::South => Some(PadButton::South),
            Button::East => Some(PadButton::East),
            Button::West => Some(PadButton::West),
            Button::North => Some(PadButton::North),
            Button::LeftTrigger => Some(PadButton::LeftShoulder),
            Button::RightTrigger => Some(PadButton::RightShoulder),
            Button::LeftThumb => Some(PadButton::LeftStick),
            Button::RightThumb => Some(PadButton::RightStick),
            Button::Select => Some(PadButton::Select),
            Button::Start => Some(PadButton::Start),
            Button::Mode => Some(PadButton::Guide),
            Button::DPadUp => Some(PadButton::DPadUp),
            Button::DPadDown => Some(PadButton::DPadDown),
            Button::DPadLeft => Some(PadButton::DPadLeft),
            Button::DPadRight => Some(PadButton::DPadRight),
            Button::LeftTrigger2
            | Button::RightTrigger2
            | Button::C
            | Button::Z
            | Button::Unknown => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gamepad::PadMessage;
    use anyhow::Result;

    fn connected(pad: usize, name: &str) -> DriverEvent {
        DriverEvent::Connected {
            pad,
            name: name.to_string(),
        }
    }

    fn rig(settings: PadSettings) -> (Pads, Receiver<Event>) {
        let (tx, events) = Tx::detached(64);
        (Pads::new(tx, settings), events)
    }

    fn keys(pads: &Pads) -> Vec<&str> {
        pads.pads
            .iter()
            .filter(|p| p.connected)
            .map(|p| &*p.key)
            .collect()
    }

    #[test]
    fn a_pad_keeps_its_key_across_a_replug_into_any_socket() {
        let (mut pads, _events) = rig(PadSettings::default());
        pads.handle(connected(0, "Xbox Controller"));
        pads.handle(connected(1, "Xbox Controller"));
        assert_eq!(
            keys(&pads),
            ["Xbox Controller", "Xbox Controller #2"],
            "two of a kind"
        );
        // The first comes back somewhere the driver has not seen it.
        pads.handle(DriverEvent::Disconnected { pad: 0 });
        pads.handle(connected(2, "Xbox Controller"));
        assert_eq!(
            keys(&pads),
            ["Xbox Controller #2", "Xbox Controller"],
            "it is the first again"
        );
        // Both out, and back in the other order to where they were.
        pads.handle(DriverEvent::Disconnected { pad: 1 });
        pads.handle(DriverEvent::Disconnected { pad: 2 });
        pads.handle(connected(1, "Xbox Controller"));
        pads.handle(connected(2, "Xbox Controller"));
        assert_eq!(
            keys(&pads),
            ["Xbox Controller #2", "Xbox Controller"],
            "each is itself"
        );
    }

    #[test]
    fn an_unplugged_pad_lets_go_before_it_is_reported_lost() -> Result<()> {
        let (mut pads, events) = rig(PadSettings::default());
        pads.handle(connected(0, "pad"));
        pads.handle(DriverEvent::Axis {
            pad: 0,
            axis: PadAxis::LeftX,
            value: 0.9,
        });
        pads.handle(DriverEvent::Button {
            pad: 0,
            button: PadButton::South,
            down: true,
        });
        while events.try_recv().is_ok() {}
        pads.handle(DriverEvent::Disconnected { pad: 0 });
        let said = |message| {
            Event::Input(InputEvent::Pad {
                device: Arc::from("pad"),
                message,
            })
        };
        assert_eq!(
            events.try_recv()?,
            said(PadMessage::Axis {
                axis: PadAxis::LeftX,
                value: 0.0
            }),
            "the stick"
        );
        assert_eq!(
            events.try_recv()?,
            said(PadMessage::Button {
                button: PadButton::South,
                down: false
            }),
            "the button"
        );
        assert_eq!(
            events.try_recv()?,
            Event::Status(Status::PadLost("pad".into())),
            "then the report"
        );
        assert_eq!(
            events.try_recv()?,
            Event::Status(Status::Pads(Vec::new())),
            "and the list"
        );
        Ok(())
    }

    #[test]
    fn a_pad_switched_off_lets_go_and_is_not_heard() -> Result<()> {
        let (mut pads, events) = rig(PadSettings::default());
        pads.handle(connected(0, "pad"));
        let press = DriverEvent::Button {
            pad: 0,
            button: PadButton::North,
            down: true,
        };
        pads.handle(press.clone());
        while events.try_recv().is_ok() {}
        pads.apply(PadSettings {
            enabled: true,
            disabled_devices: vec!["pad".into()],
        });
        assert!(
            matches!(
                events.try_recv()?,
                Event::Input(InputEvent::Pad {
                    message: PadMessage::Button { down: false, .. },
                    ..
                })
            ),
            "it lets go"
        );
        assert!(
            matches!(events.try_recv()?, Event::Status(Status::Pads(list)) if list.iter().all(|d| d.disabled)),
            "it is listed as off"
        );
        pads.handle(press);
        assert!(events.try_recv().is_err(), "and says nothing more");
        Ok(())
    }
}

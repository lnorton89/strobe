// ============================================================================
// Module:       strobe_io::midi_out
// Description:  The MIDI feedback sender: a thread that owns the output
//               ports, opens one per device key on first use, and sends
//               what the frame queued without the frame ever waiting.
//
// Dependencies: midir (feature `midi`); crate::{message, midi_feedback}
// ============================================================================

//! Sending MIDI feedback (backlog P-05, D257).
//!
//! The frame calls [`Sender::send`], which only `try_send`s into a bounded
//! queue ([`QUEUE`]); a full queue drops the message and counts it
//! ([`Sender::dropped`]). [`crate::midi_feedback::MidiDiffer`] sends a value
//! again when it next changes, so a dropped one is never stuck.
//!
//! The thread keys output ports exactly as the input worker keys input
//! ports ([`crate::message::device_keys`]), so a mapping's device names the
//! controller's output too: most controllers show the same name both ways.
//! A port is opened the first time something is sent to its key, the port
//! list is read again at most every [`RESCAN`], and a port whose send fails
//! (unplugged) is closed and found again later. A message for a key with
//! no output port is dropped quietly: plenty of controllers have none.
//!
//! Without the `midi` feature the sender starts and drops everything.

use crate::midi_feedback::MidiOut;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// Messages that can wait for the thread.
const QUEUE: usize = 256;

/// The least time between two readings of the output port list. Only the
/// device thread reads it, so a build without `midi` does not have it.
#[cfg(feature = "midi")]
const RESCAN: std::time::Duration = std::time::Duration::from_secs(2);

/// Device keys the thread could not deliver to, shared with the frame.
#[derive(Clone, Debug, Default)]
struct Undelivered(Arc<Mutex<Vec<Arc<str>>>>);

impl Undelivered {
    fn push(&self, key: &str) {
        if let Ok(mut keys) = self.0.lock()
            && !keys.iter().any(|k| k.as_ref() == key)
        {
            keys.push(Arc::from(key));
        }
    }

    fn take(&self, into: &mut Vec<Arc<str>>) {
        // Busy for a moment: the frame asks again next time.
        if let Ok(mut keys) = self.0.try_lock() {
            into.append(&mut keys);
        }
    }
}

/// How long a device with no open port waits before its values are sent
/// again and its port tried again.
#[cfg(any(feature = "midi", test))]
const RETRY: std::time::Duration = std::time::Duration::from_secs(10);

enum Job {
    Send(MidiOut),
    Stop,
}

/// Device keys whose output port is to be opened afresh
/// ([`Sender::device_changed`]). Beside the queue and not in it: a full
/// queue must not lose one.
#[derive(Clone, Debug, Default)]
struct Changed(Arc<Mutex<Vec<String>>>);

impl Changed {
    fn push(&self, key: &str) {
        let mut keys = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !keys.iter().any(|k| k == key) {
            keys.push(key.to_string());
        }
    }

    #[cfg(any(feature = "midi", test))]
    fn take(&self) -> Vec<String> {
        let mut keys = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Nothing to take is the case of every message but a few a night.
        if keys.is_empty() {
            Vec::new()
        } else {
            std::mem::take(&mut *keys)
        }
    }
}

/// The sending thread and its queue.
#[derive(Debug)]
pub struct Sender {
    jobs: SyncSender<Job>,
    dropped: Arc<AtomicU64>,
    undelivered: Undelivered,
    changed: Changed,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Send(out) => write!(f, "Send({out:?})"),
            Self::Stop => f.write_str("Stop"),
        }
    }
}

impl Sender {
    /// Starts the thread.
    ///
    /// # Errors
    ///
    /// When the OS will not start a thread.
    pub fn start() -> std::io::Result<Self> {
        let (jobs, queue) = sync_channel(QUEUE);
        let undelivered = Undelivered::default();
        let theirs = undelivered.clone();
        let changed = Changed::default();
        let seen = changed.clone();
        let thread = std::thread::Builder::new()
            .name("strobe-midi-out".to_string())
            .spawn(move || run(&queue, theirs, &seen))?;
        Ok(Self {
            jobs,
            dropped: Arc::new(AtomicU64::new(0)),
            undelivered,
            changed,
            thread: Some(thread),
        })
    }

    /// The device `key` left or came back, as the input side's port list
    /// says: the output port held for it is let go, and the next message
    /// opens the one it has now. A port whose device was pulled out can
    /// go on taking messages without an error, so a send that fails is not
    /// to be waited for: the controller, back in its socket, would get no
    /// feedback until feedback was switched off and on (D1200). Never waits.
    pub fn device_changed(&self, key: &str) {
        self.changed.push(key);
    }

    /// Queues every message in `out` (which it empties) without waiting. A
    /// device whose message found the queue full is reported by
    /// [`Self::take_undelivered`]: the frame has marked the value as shown,
    /// and a pad or a motor fader would otherwise stay wrong until its
    /// control next moved.
    pub fn send(&self, out: &mut Vec<MidiOut>) {
        for message in out.drain(..) {
            let refused = match self.jobs.try_send(Job::Send(message)) {
                Ok(()) => continue,
                Err(TrySendError::Full(job)) => job,
                // The thread is gone: nothing would take a second try.
                Err(TrySendError::Disconnected(_)) => {
                    self.dropped.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
            };
            self.dropped.fetch_add(1, Ordering::Relaxed);
            if let Job::Send(message) = refused {
                self.undelivered.push(&message.device);
            }
        }
    }

    /// Moves the devices whose messages were dropped for want of an open
    /// port (and are due a retry) into `into`; the caller resends their
    /// values (P-17, D913). Never waits, and allocates only when there is
    /// one to report.
    pub fn take_undelivered(&self, into: &mut Vec<Arc<str>>) {
        self.undelivered.take(into);
    }

    /// Messages dropped because the queue was full.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        // A full queue still ends: the thread exits when the channel
        // disconnects, which dropping `jobs` below does.
        let _ = self.jobs.try_send(Job::Stop);
        if let Some(thread) = self.thread.take() {
            let (jobs, _) = sync_channel(0);
            drop(std::mem::replace(&mut self.jobs, jobs));
            // Waits for the sender; a panic in it already aborted the process
            // in release builds.
            let _ = thread.join();
        }
    }
}

/// Opens ports for the sender's thread. A trait so a test can script a port
/// that is busy the first time.
#[cfg(any(feature = "midi", test))]
trait Backend {
    type Conn: Connection;
    /// Tries to open the output port for `key`; `Err` when it has none yet
    /// or would not open.
    fn open(&mut self, key: &str) -> Result<Self::Conn, ()>;
}

/// An open output port.
#[cfg(any(feature = "midi", test))]
trait Connection {
    /// Sends one message; `Err` when the device went away.
    fn send(&mut self, bytes: &[u8]) -> Result<(), String>;
}

/// The sender thread's state: open ports, and the devices whose messages
/// were dropped for want of one, which are tried again every [`RETRY`].
#[cfg(any(feature = "midi", test))]
struct Router<B: Backend> {
    backend: B,
    open: std::collections::HashMap<String, B::Conn>,
    /// Device key to when it is next reported as undelivered.
    pending: std::collections::HashMap<String, std::time::Instant>,
    undelivered: Undelivered,
    changed: Changed,
}

#[cfg(any(feature = "midi", test))]
impl<B: Backend> Router<B> {
    fn new(backend: B, undelivered: Undelivered, changed: Changed) -> Self {
        Self {
            backend,
            open: std::collections::HashMap::new(),
            pending: std::collections::HashMap::new(),
            undelivered,
            changed,
        }
    }

    /// Lets go of the ports of devices that left or came back since the
    /// last message ([`Sender::device_changed`]).
    fn drop_changed(&mut self) {
        for key in self.changed.take() {
            if self.open.remove(&key).is_some() {
                log::info!("MIDI feedback: {key} left or came back; its port is opened again");
            }
        }
    }

    /// Sends one message, opening the port first if need be. A message with
    /// nowhere to go is dropped, and its device is marked for a retry.
    fn handle(&mut self, out: &MidiOut, now: std::time::Instant) {
        self.drop_changed();
        let key = out.device.as_ref();
        if !self.open.contains_key(key) {
            match self.backend.open(key) {
                Ok(connection) => {
                    log::info!("MIDI feedback: sending to {key}");
                    self.open.insert(key.to_string(), connection);
                    self.pending.remove(key);
                }
                Err(()) => {
                    self.pending.entry(key.to_string()).or_insert(now + RETRY);
                    return;
                }
            }
        }
        let Some(connection) = self.open.get_mut(key) else {
            return;
        };
        let Err(error) = connection.send(&out.bytes) else {
            return;
        };
        log::warn!("MIDI feedback: {key} stopped taking messages ({error}); closed");
        self.open.remove(key);
        // The port is one the device had before it was pulled out. If it is
        // back, this message goes to its new port now: the next one would
        // open it and clear the retry, and this value would never be sent
        // again, a light left wrong until its control next moves (D1191).
        if let Ok(mut fresh) = self.backend.open(key)
            && fresh.send(&out.bytes).is_ok()
        {
            log::info!("MIDI feedback: sending to {key} again");
            self.open.insert(key.to_string(), fresh);
            return;
        }
        self.pending.insert(key.to_string(), now + RETRY);
    }

    /// Reports each device whose retry is due, so the frame sends its
    /// values again and the next message tries the port.
    fn tick(&mut self, now: std::time::Instant) {
        self.drop_changed();
        for (key, due) in &mut self.pending {
            if *due <= now {
                *due = now + RETRY;
                log::debug!("MIDI feedback: {key} has no open port; its values are sent again");
                self.undelivered.push(key);
            }
        }
    }
}

#[cfg(feature = "midi")]
mod ports {
    use super::{Backend, Connection, RESCAN};
    use crate::message::device_keys;
    use midir::{MidiOutput, MidiOutputConnection};
    use std::time::Instant;

    impl Connection for MidiOutputConnection {
        fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
            MidiOutputConnection::send(self, bytes).map_err(|e| e.to_string())
        }
    }

    /// The system's output ports, read again at most every [`RESCAN`].
    #[derive(Default)]
    pub(super) struct Midir {
        last_scan: Option<Instant>,
        known: Vec<String>,
    }

    impl Backend for Midir {
        type Conn = MidiOutputConnection;

        fn open(&mut self, key: &str) -> Result<MidiOutputConnection, ()> {
            let due = self.last_scan.is_none_or(|at| at.elapsed() >= RESCAN);
            if !due && !self.known.iter().any(|k| k == key) {
                return Err(());
            }
            if due {
                self.last_scan = Some(Instant::now());
            }
            let scanner = MidiOutput::new("strobe-out-scan").map_err(|_| ())?;
            let ports = scanner.ports();
            let names: Vec<String> = ports
                .iter()
                .map(|port| scanner.port_name(port).unwrap_or_default())
                .collect();
            self.known = device_keys(names.iter().map(String::as_str));
            let port = self
                .known
                .iter()
                .position(|k| k == key)
                .and_then(|i| ports.get(i))
                .ok_or(())?;
            scanner.connect(port, "strobe-feedback").map_err(|error| {
                log::warn!("MIDI feedback: {key} would not open: {error}");
                // Not tried again before the next scan.
                self.known.retain(|k| k != key);
            })
        }
    }
}

#[cfg(feature = "midi")]
fn run(queue: &Receiver<Job>, undelivered: Undelivered, changed: &Changed) {
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant};

    let mut router = Router::new(ports::Midir::default(), undelivered, changed.clone());
    loop {
        match queue.recv_timeout(Duration::from_secs(1)) {
            Ok(Job::Send(out)) => router.handle(&out, Instant::now()),
            Ok(Job::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        router.tick(Instant::now());
    }
}

#[cfg(not(feature = "midi"))]
fn run(queue: &Receiver<Job>, _undelivered: Undelivered, _changed: &Changed) {
    while let Ok(job) = queue.recv() {
        if let Job::Stop = job {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn a_device_with_no_output_is_harmless_and_dropping_the_sender_ends_the_thread() -> Result<()> {
        let sender = Sender::start()?;
        let mut out: Vec<MidiOut> = (0..10)
            .map(|i| MidiOut {
                device: Arc::from("no such device"),
                bytes: [0xB0, i, 0],
            })
            .collect();
        sender.send(&mut out);
        assert!(out.is_empty(), "the batch was taken");
        assert_eq!(sender.dropped(), 0, "ten fit in the queue");
        // Nothing can be opened for that key, so nothing is waited on.
        drop(sender);
        Ok(())
    }

    #[test]
    fn a_value_that_found_the_queue_full_has_its_device_sent_again() -> Result<()> {
        // A thread stuck in a slow driver: nothing takes from the queue.
        let (jobs, _stuck) = sync_channel(1);
        let sender = Sender {
            jobs,
            dropped: Arc::new(AtomicU64::new(0)),
            undelivered: Undelivered::default(),
            changed: Changed::default(),
            thread: None,
        };
        let value = |device: &str, value| MidiOut {
            device: Arc::from(device),
            bytes: [0xB0, 7, value],
        };
        sender.send(&mut vec![value("pads", 1)]);
        let mut again = Vec::new();
        sender.take_undelivered(&mut again);
        assert!(again.is_empty(), "the first one fitted: {again:?}");
        sender.send(&mut vec![value("faders", 2), value("faders", 3)]);
        sender.take_undelivered(&mut again);
        assert_eq!(sender.dropped(), 2, "both were dropped");
        assert_eq!(
            again.iter().map(AsRef::as_ref).collect::<Vec<&str>>(),
            ["faders"],
            "the frame is told to send that device's values again"
        );
        Ok(())
    }

    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    struct Port(Rc<Cell<u32>>);
    impl Connection for Port {
        fn send(&mut self, _bytes: &[u8]) -> Result<(), String> {
            self.0.set(self.0.get() + 1);
            Ok(())
        }
    }

    /// A port that takes messages until its device is pulled out.
    struct Pulled {
        gone: Rc<Cell<bool>>,
        mine: bool,
        got: Rc<std::cell::RefCell<Vec<u8>>>,
    }
    impl Connection for Pulled {
        fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
            // A port opened before the device went stays dead when it is back.
            if self.gone.get() {
                self.mine = false;
            }
            if !self.mine {
                return Err("the device is gone".to_string());
            }
            self.got.borrow_mut().extend(bytes.get(2).copied());
            Ok(())
        }
    }

    struct Replug {
        gone: Rc<Cell<bool>>,
        got: Rc<std::cell::RefCell<Vec<u8>>>,
    }
    impl Backend for Replug {
        type Conn = Pulled;
        fn open(&mut self, _key: &str) -> Result<Pulled, ()> {
            if self.gone.get() {
                return Err(());
            }
            Ok(Pulled {
                gone: Rc::clone(&self.gone),
                mine: true,
                got: Rc::clone(&self.got),
            })
        }
    }

    /// A port that goes on taking messages after its device was pulled out,
    /// and delivers none of them: `alive` is the plugging-in it belongs to.
    struct Quiet {
        mine: u32,
        alive: Rc<Cell<u32>>,
        got: Rc<std::cell::RefCell<Vec<u8>>>,
    }
    impl Connection for Quiet {
        fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
            if self.mine == self.alive.get() {
                self.got.borrow_mut().extend(bytes.get(2).copied());
            }
            Ok(())
        }
    }

    struct QuietPorts {
        alive: Rc<Cell<u32>>,
        got: Rc<std::cell::RefCell<Vec<u8>>>,
    }
    impl Backend for QuietPorts {
        type Conn = Quiet;
        fn open(&mut self, _key: &str) -> Result<Quiet, ()> {
            Ok(Quiet {
                mine: self.alive.get(),
                alive: Rc::clone(&self.alive),
                got: Rc::clone(&self.got),
            })
        }
    }

    #[test]
    fn a_replugged_device_whose_old_port_fails_nothing_gets_a_new_port() -> Result<()> {
        let alive = Rc::new(Cell::new(1));
        let got = Rc::new(std::cell::RefCell::new(Vec::new()));
        let changed = Changed::default();
        let mut router = Router::new(
            QuietPorts {
                alive: Rc::clone(&alive),
                got: Rc::clone(&got),
            },
            Undelivered::default(),
            changed.clone(),
        );
        let value = |device: &str, value| MidiOut {
            device: Arc::from(device),
            bytes: [0xB0, 7, value],
        };
        let start = Instant::now();
        router.handle(&value("pads", 1), start);
        router.handle(&value("faders", 9), start);
        // Pulled out and put back: the input side sees it leave and return.
        alive.set(2);
        changed.push("pads");
        changed.push("pads");
        router.handle(&value("pads", 2), start);
        router.handle(&value("pads", 3), start);
        assert_eq!(
            *got.borrow(),
            [1, 9, 2, 3],
            "what is sent after the replug reaches the controller"
        );
        assert!(
            router.open.contains_key("faders"),
            "another device's port stays"
        );
        Ok(())
    }

    #[test]
    fn every_value_sent_after_a_replug_arrives_the_first_too() -> Result<()> {
        let gone = Rc::new(Cell::new(false));
        let got = Rc::new(std::cell::RefCell::new(Vec::new()));
        let undelivered = Undelivered::default();
        let mut router = Router::new(
            Replug {
                gone: Rc::clone(&gone),
                got: Rc::clone(&got),
            },
            undelivered.clone(),
            Changed::default(),
        );
        let value = |value| MidiOut {
            device: Arc::from("pads"),
            bytes: [0xB0, 7, value],
        };
        let start = Instant::now();
        router.handle(&value(1), start);
        // Pulled out and put back with nothing sent meanwhile: the router
        // still holds the old port. The app sends every value again.
        gone.set(true);
        if let Some(port) = router.open.get_mut("pads") {
            let _ = port.send(&[0, 0, 0]);
        }
        got.borrow_mut().clear();
        gone.set(false);
        for n in 2..=4 {
            router.handle(&value(n), start);
        }
        let mut keys = Vec::new();
        router.tick(start + RETRY * 2);
        undelivered.take(&mut keys);
        assert!(keys.is_empty(), "and nothing is asked for again: {keys:?}");
        assert_eq!(*got.borrow(), [2, 3, 4], "all three, in order");
        Ok(())
    }

    /// Refuses the first `busy` opens, as a port another program holds.
    struct Scripted {
        busy: u32,
        sent: Rc<Cell<u32>>,
    }
    impl Backend for Scripted {
        type Conn = Port;
        fn open(&mut self, _key: &str) -> Result<Port, ()> {
            if self.busy > 0 {
                self.busy -= 1;
                return Err(());
            }
            Ok(Port(Rc::clone(&self.sent)))
        }
    }

    #[test]
    fn a_busy_port_is_reported_after_the_retry_delay_and_then_opens() -> Result<()> {
        let sent = Rc::new(Cell::new(0));
        let undelivered = Undelivered::default();
        let mut router = Router::new(
            Scripted {
                busy: 1,
                sent: Rc::clone(&sent),
            },
            undelivered.clone(),
            Changed::default(),
        );
        let message = MidiOut {
            device: Arc::from("pads"),
            bytes: [0x90, 1, 127],
        };
        let start = Instant::now();
        router.handle(&message, start);
        assert_eq!(
            sent.get(),
            0,
            "the first open failed, the message was dropped"
        );
        let mut keys = Vec::new();
        router.tick(start + Duration::from_secs(5));
        undelivered.take(&mut keys);
        assert!(keys.is_empty(), "not before the retry delay");
        router.tick(start + RETRY);
        undelivered.take(&mut keys);
        assert_eq!(keys.len(), 1, "the device is reported for a resend");
        router.handle(&message, start + RETRY);
        assert_eq!(sent.get(), 1, "the second open succeeded without a replug");
        router.tick(start + RETRY * 3);
        undelivered.take(&mut keys);
        assert_eq!(keys.len(), 1, "an open port is not reported again");
        Ok(())
    }
}

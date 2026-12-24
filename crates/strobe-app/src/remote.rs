// ============================================================================
// Module:       strobe_app::remote
// Description:  Show control as the app holds it: the MIDI, OSC and game
//               controller workers, the
//               mapper with its mappings and macros, the fav slots, the
//               activity log, and the saved file. Drained once per frame.
//
// Dependencies: strobe-io (Hub, Engine, ShowControl); crate::prefs (the
//               debounced atomic writer); strobe-scene (FavSlots)
// ============================================================================

//! The app's side of show control (D170 to D177).
//!
//! [`Remote`] owns everything `strobe-io` provides and the little the app
//! adds to it:
//!
//! - **The workers**, started once. `--no-midi` leaves MIDI out and
//!   `--no-gamepad` the game controllers (D1320); OSC is off
//!   until `--osc` or the MAP pane's switch turns it on.
//! - **The drain.** [`Remote::drain`] runs once per scene frame, before the
//!   scene advances (step 1 of the frame in `docs/ARCHITECTURE.md`). It takes
//!   at most [`MAX_PER_FRAME`] events, never blocks, runs each through the
//!   mapper (which writes the control banks directly) and returns the
//!   non-control results as [`Output`]s for the app to carry out through the
//!   same actions its buttons use.
//!   Then every stick still pushed moves its control on by this frame's
//!   time ([`Engine::tick`], D1322).
//! - **The activity log**, the last [`LOG_LINES`] things heard and what each
//!   did, for the MAP pane's monitor. A fader sweep is one line with a count,
//!   not a hundred lines.
//! - **The file**, `show-control.json` in the data directory, written by the
//!   same debounced atomic writer as the UI preferences, never from the
//!   paint path, and never in screenshot mode.
//!
//! ## Command-line overrides are not saved
//!
//! `--osc`, `--osc-port` and `--osc-all-interfaces` change what runs *this
//! time*. The saved settings stay as the operator left them: a run with
//! `--osc-all-interfaces` must not leave the next launch open to the network
//! (D172). Changing a setting in the MAP pane is an explicit choice of that
//! setting: it is saved, and the others stay as they were saved even while a
//! flag holds them (D1260).

use crate::commands::CommandId;
use crate::prefs::{Debounce, Format, Saver};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use strobe_io::config::{FILE, MidiSettings, OscSettings, PadSettings, ShowControl};
use strobe_io::mapping::conflicting;
use strobe_io::target::{Resolution, Scope, State, resolve};
use strobe_io::{
    DeviceInfo, Engine, Event, Hub, InputEvent, Mapping, Outcome, Output, Source, Status, Target,
};
use strobe_scene::control::ControlBank;
use strobe_scene::preset::FavSlots;

/// The most events taken from the queue in one frame. A fader sweep sends
/// hundreds a second; thirty-odd per frame at 60 fps is plenty and a flood
/// beyond that waits for the next frame (or is dropped by the queue).
pub const MAX_PER_FRAME: usize = 256;

/// Lines the activity monitor keeps.
pub const LOG_LINES: usize = 64;

/// The most time one frame moves a control a stick is pushing: after a
/// stall (a scene compiling) it goes on from there instead of leaping.
const LONGEST_PUSH: Duration = Duration::from_millis(100);

/// How long to wait for the writer at shutdown.
const FINISH_LIMIT: Duration = Duration::from_secs(2);

/// What the command line asked for this run.
#[derive(Clone, Debug, Default)]
pub struct Overrides {
    /// Start the workers at all (false in screenshot mode).
    pub workers: bool,
    /// `--osc`: listen for OSC this run.
    pub osc: bool,
    /// `--osc-port`.
    pub osc_port: Option<u16>,
    /// `--osc-all-interfaces`.
    pub osc_all_interfaces: bool,
    /// `--no-midi`.
    pub no_midi: bool,
    /// `--no-gamepad`.
    pub no_gamepad: bool,
    /// The file to read (and write, unless `read_only`), instead of the data
    /// directory's.
    pub file: Option<PathBuf>,
    /// Never write the file (screenshot mode).
    pub read_only: bool,
}

/// What the OSC listener is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OscState {
    /// Not listening.
    Off,
    /// Listening here.
    Listening(SocketAddr),
    /// Could not listen.
    Error(String),
}

/// One line of the activity monitor.
#[derive(Clone, Debug)]
pub struct Line {
    /// Seconds since the app started when it was last heard.
    pub at: f32,
    /// What was heard.
    pub text: String,
    /// What it did.
    pub result: String,
    /// How many times in a row.
    pub count: u32,
    /// Where it came from; `None` for a system line (a device came or went).
    pub source: Option<Source>,
}

/// How many of the latest lines a new message may fold into.
const FOLD_WINDOW: usize = 8;

/// The last things heard.
#[derive(Clone, Debug, Default)]
pub struct Activity {
    lines: VecDeque<Line>,
}

impl Activity {
    /// Adds a line, or folds it into the latest line of the same source when
    /// that has the same result and is among the last [`FOLD_WINDOW`] lines
    /// (a fader moving, or two moved together; P-21, D914).
    ///
    /// Returns whether it started a new line, which is when the caller logs
    /// it: a fader sweep is one line in the log, not hundreds.
    pub fn note(&mut self, at: f32, text: String, result: String, source: Option<Source>) -> bool {
        if let Some(source) = source.as_ref()
            && let Some(line) = self
                .lines
                .iter_mut()
                .rev()
                .take(FOLD_WINDOW)
                .find(|line| line.source.as_ref() == Some(source))
            && line.result == result
        {
            line.at = at;
            line.text = text;
            line.count = line.count.saturating_add(1);
            return false;
        }
        if self.lines.len() >= LOG_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(Line {
            at,
            text,
            result,
            count: 1,
            source,
        });
        true
    }

    /// The lines, oldest first.
    pub fn lines(&self) -> impl DoubleEndedIterator<Item = &Line> {
        self.lines.iter()
    }

    /// How many lines there are.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether nothing has been heard.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Forgets everything.
    pub fn clear(&mut self) {
        self.lines.clear();
    }
}

/// The state of every mapping and macro against what is playing now.
#[derive(Clone, Debug, Default)]
pub struct Evaluated {
    /// One per mapping, in order.
    pub mappings: Vec<Resolution>,
    /// One per macro (pinned or not), in order.
    pub macros: Vec<Resolution>,
    /// One per macro, in order: what it reaches and which macros fight it
    /// for the same control (D713). Shared with the remote's cache (D784).
    pub inspections: Arc<Vec<strobe_io::macros::Inspection>>,
}

/// Show control.
pub struct Remote {
    hub: Option<Hub>,
    /// The mapper: mappings, macros, learn.
    pub engine: Engine,
    /// OSC as the operator saved it.
    pub osc_saved: OscSettings,
    /// OSC as it is running (the saved settings plus command-line overrides).
    pub osc: OscSettings,
    /// MIDI as the operator saved it.
    pub midi_saved: MidiSettings,
    /// MIDI as it is running (the saved settings plus `--no-midi`).
    pub midi: MidiSettings,
    /// Game controllers as the operator saved them.
    pub gamepad_saved: PadSettings,
    /// Game controllers as they are running (plus `--no-gamepad`).
    pub gamepad: PadSettings,
    /// The fav slots.
    pub favs: FavSlots,
    /// Keyboard shortcut overrides, by command id.
    pub hotkeys: std::collections::BTreeMap<String, String>,
    /// MIDI inputs as the worker last listed them.
    pub devices: Vec<DeviceInfo>,
    /// Why MIDI cannot run at all, if it cannot.
    pub midi_note: Option<String>,
    /// Game controllers as the worker last listed them.
    pub pads: Vec<DeviceInfo>,
    /// Why no game controller can be heard at all, if none can.
    pub pads_note: Option<String>,
    /// The OSC listener.
    pub osc_state: OscState,
    /// Messages dropped because the app did not drain fast enough.
    pub dropped: u64,
    /// What was wrong with the file when it was read.
    pub problems: Vec<String>,
    /// The last things heard.
    pub activity: Activity,
    /// The mapping learn last bound, for the pane to scroll to.
    pub learned: Option<usize>,
    /// OSC feedback out (D209).
    pub feedback: FeedbackOut,
    /// MIDI feedback out (D257).
    pub midi_feedback: MidiFeedbackOut,
    started: Instant,
    /// When the last drain was, for how long a stick has pushed since.
    drained: Option<Instant>,
    path: Option<PathBuf>,
    snapshot: ShowControl,
    debounce: Debounce,
    saver: Option<Saver>,
    events: Vec<Event>,
    /// The last [`Remote::evaluated`] and what it was worked out from.
    evaluated: Option<EvalCache>,
    /// How many times [`Remote::evaluated`] worked it out, for the tests.
    evaluations: u64,
}

/// An [`Evaluated`] kept with a copy of everything it depends on, so the
/// strip and the MAP pane redo the work (and its strings) only when one of
/// them changes, not every frame (D800). It is the one cache of the
/// evaluation: it also covers the macro inspection D784 kept on its own
/// (every macro compared with every other), whose inputs, the macros and
/// both banks' definitions, are part of this key.
///
/// Comparing the copy is a walk with no allocation. The banks are compared
/// by their shared definitions (`ControlBank::shared_defs`): a bank built
/// for another scene answers a different handle. A control's value never
/// changes a resolution, so values are not part of it.
struct EvalCache {
    mappings: Vec<Mapping>,
    macros: strobe_io::MacroSet,
    favs: FavSlots,
    presets: Vec<String>,
    scene: Option<std::sync::Arc<[strobe_scene::control::ControlDef]>>,
    meta: Option<std::sync::Arc<[strobe_scene::control::ControlDef]>>,
    armed: Option<strobe_io::engine::Armed>,
    evaluated: std::rc::Rc<Evaluated>,
}

/// Whether two optional banks have the same definitions.
fn same_defs(
    kept: Option<&std::sync::Arc<[strobe_scene::control::ControlDef]>>,
    bank: Option<&ControlBank>,
) -> bool {
    match (kept, bank) {
        (Some(kept), Some(bank)) => std::sync::Arc::ptr_eq(kept, &bank.shared_defs()),
        (None, None) => true,
        (Some(_) | None, _) => false,
    }
}

/// OSC feedback out (D209): what changed, sent on a thread of its own.
#[derive(Debug, Default)]
pub struct FeedbackOut {
    differ: strobe_io::feedback::Differ,
    sender: Option<strobe_io::feedback::Sender>,
    values: Vec<strobe_io::feedback::Value>,
    target: Option<std::net::SocketAddr>,
    /// The host name being looked up, or looked up last, and its port.
    lookup: Option<(String, u16)>,
    /// The OSC settings as last applied, for the loop check on an answer.
    settings: OscSettings,
    /// When a lookup that failed is made again ([`Self::LOOKUP_AGAIN`]).
    retry: Option<Instant>,
    /// Resolves host names, if not the system's (a test's).
    resolver: Option<strobe_io::feedback::Resolver>,
    /// Why the feedback setting cannot be used, for the MAP pane.
    pub note: Option<String>,
}

impl FeedbackOut {
    /// How long after a host name was not found it is looked up again: a
    /// tablet that joins the Wi-Fi after Strobe started would otherwise get
    /// no feedback until the setting was touched (D1200).
    const LOOKUP_AGAIN: std::time::Duration = std::time::Duration::from_secs(30);

    /// Applies the settings: starts the sender the first time it has
    /// somewhere to send (never without the workers, as in screenshot
    /// mode), and sends everything again to a new target. A host name is
    /// looked up on the sender's side and the answer taken in [`Self::frame`]
    /// (P-16, D915); an address literal is used at once.
    fn configure(&mut self, settings: &OscSettings, workers: bool) {
        use strobe_io::feedback::{Plan, plan};
        self.settings = settings.clone();
        let target = match plan(settings) {
            Ok(Plan::Off) => {
                self.note = None;
                self.lookup = None;
                None
            }
            Ok(Plan::Address(address)) => {
                self.note = None;
                self.lookup = None;
                Some(address)
            }
            Ok(Plan::Lookup { host, port }) => {
                let key = (host, port);
                if self.lookup.as_ref() == Some(&key) || !workers {
                    return;
                }
                self.ensure_sender();
                let Some(sender) = &self.sender else {
                    return;
                };
                sender.resolve(&key.0, key.1);
                self.note = Some(format!("looking up {}...", key.0));
                self.lookup = Some(key);
                None
            }
            Err(why) => {
                log::warn!("OSC feedback: {why}");
                self.note = Some(why);
                self.lookup = None;
                None
            }
        };
        self.apply_target(target, workers);
    }

    fn ensure_sender(&mut self) {
        if self.sender.is_none() {
            let started = match &self.resolver {
                Some(resolver) => strobe_io::feedback::Sender::start_with(resolver.clone()),
                None => strobe_io::feedback::Sender::start(),
            };
            self.sender = started
                .map_err(|e| log::warn!("OSC feedback: no thread: {e}"))
                .ok();
        }
    }

    fn apply_target(&mut self, target: Option<std::net::SocketAddr>, workers: bool) {
        self.retry = None;
        if target == self.target {
            return;
        }
        self.target = target;
        if target.is_some() && workers {
            self.ensure_sender();
        }
        if let Some(sender) = &self.sender {
            sender.retarget(target);
        }
        self.differ.resend_all();
    }

    /// Takes the answer of a host name lookup, if one has ended.
    fn poll_lookup(&mut self, now: Instant) {
        let Some(answer) = self.sender.as_ref().and_then(|s| s.take_resolved()) else {
            if self.retry.is_some_and(|at| now >= at)
                && let (Some((host, port)), Some(sender)) = (&self.lookup, &self.sender)
            {
                self.retry = None;
                sender.resolve(host, *port);
            }
            return;
        };
        if self.lookup.as_ref() != Some(&(answer.host.clone(), answer.port)) {
            // The setting moved on while it was looking.
            return;
        }
        let not_found = answer.address.is_err();
        let checked = answer
            .address
            .and_then(|a| strobe_io::feedback::check_loop(&self.settings, a).map(|()| a));
        let target = match checked {
            Ok(address) => {
                self.note = None;
                Some(address)
            }
            Err(why) => {
                log::warn!("OSC feedback: {why}");
                self.note = Some(why);
                None
            }
        };
        self.apply_target(target, true);
        if not_found {
            self.retry = Some(now + Self::LOOKUP_AGAIN);
        }
    }

    /// Where feedback is going, if anywhere.
    pub fn target(&self) -> Option<std::net::SocketAddr> {
        self.target.filter(|_| self.sender.is_some())
    }

    /// Values dropped because the sender's queue was full.
    pub fn dropped(&self) -> u64 {
        self.sender
            .as_ref()
            .map_or(0, strobe_io::feedback::Sender::dropped)
    }

    /// Once per scene frame: sends what changed, when a send is due.
    pub fn frame(
        &mut self,
        now: Instant,
        scene: Option<&strobe_scene::control::ControlBank>,
        meta: Option<&strobe_scene::control::ControlBank>,
        state: strobe_io::feedback::ShowState,
    ) {
        self.poll_lookup(now);
        let Some(sender) = self.sender.as_ref().filter(|_| self.target.is_some()) else {
            return;
        };
        self.differ
            .collect(now, scene, meta, state, &mut self.values);
        if !self.values.is_empty() {
            sender.send(&mut self.values);
        }
    }
}

/// MIDI feedback out (D257): each MIDI mapping's control sent back to its
/// device, on a thread of its own.
#[derive(Debug, Default)]
pub struct MidiFeedbackOut {
    differ: strobe_io::midi_feedback::MidiDiffer,
    sender: Option<strobe_io::midi_feedback::Sender>,
    out: Vec<strobe_io::midi_feedback::MidiOut>,
    /// Devices to send everything again to, reused each frame.
    undelivered: Vec<std::sync::Arc<str>>,
}

impl MidiFeedbackOut {
    /// Starts or stops the sender to match the setting (never without the
    /// workers), and sends everything again when it starts.
    fn configure(&mut self, settings: &MidiSettings, workers: bool) {
        let wanted = settings.enabled && settings.feedback && workers;
        match (wanted, self.sender.is_some()) {
            (true, false) => {
                self.sender = strobe_io::midi_feedback::Sender::start()
                    .map_err(|e| log::warn!("MIDI feedback: no thread: {e}"))
                    .ok();
                self.differ.resend_all();
            }
            (false, true) => self.sender = None,
            (true, true) | (false, false) => {}
        }
    }

    /// Whether feedback is being sent.
    pub fn running(&self) -> bool {
        self.sender.is_some()
    }

    /// The device left or came back: its feedback port is opened afresh.
    fn device_changed(&self, key: &str) {
        if let Some(sender) = &self.sender {
            sender.device_changed(key);
        }
    }

    /// Messages dropped because the sender's queue was full.
    pub fn dropped(&self) -> u64 {
        self.sender
            .as_ref()
            .map_or(0, strobe_io::midi_feedback::Sender::dropped)
    }
}

impl Remote {
    /// Once per scene frame: sends each MIDI mapping's control back to its
    /// device, when feedback is on and a send is due (D257).
    pub fn midi_feedback_frame(
        &mut self,
        now: Instant,
        scene: Option<&strobe_scene::control::ControlBank>,
        meta: Option<&strobe_scene::control::ControlBank>,
        faders: strobe_io::Faders,
    ) {
        let out = &mut self.midi_feedback;
        let Some(sender) = out.sender.as_ref() else {
            return;
        };
        sender.take_undelivered(&mut out.undelivered);
        for device in out.undelivered.drain(..) {
            out.differ.resend_device(&device);
        }
        out.differ.collect(
            now,
            &self.engine.mappings,
            &self.engine.macros,
            (scene, meta),
            faders,
            &mut out.out,
        );
        if !out.out.is_empty() {
            sender.send(&mut out.out);
        }
    }

    /// Reads the file, applies the overrides and starts the workers.
    pub fn new(data_dir: &Path, overrides: &Overrides, now: Instant) -> Self {
        let path = overrides
            .file
            .clone()
            .unwrap_or_else(|| data_dir.join(FILE));
        let loaded = ShowControl::load(&path);
        // A file with unreadable parts that could not be kept is not
        // written over this run (D750).
        let mut kept = true;
        if !loaded.problems.is_empty() {
            for problem in &loaded.problems {
                log::warn!("{}: {problem}", path.display());
            }
            if !overrides.read_only {
                kept = crate::prefs::keep_a_copy(&path);
            }
            // The log is not where an operator looks (D992).
            strobe_diag::failure::report(
                strobe_diag::failure::Failure::new(
                    strobe_diag::failure::Subsystem::Io,
                    "show-control",
                )
                .path(&path)
                .message(format!(
                    "parts of {} were not used: {}",
                    path.display(),
                    loaded.problems.join("; ")
                ))
                .action("the original is kept as a .bak beside it; fix it there"),
            );
        }
        let config = loaded.config;
        let mut osc = config.osc.clone();
        if overrides.osc {
            osc.enabled = true;
        }
        if let Some(port) = overrides.osc_port {
            osc.port = port;
        }
        if overrides.osc_all_interfaces {
            osc.all_interfaces = true;
        }
        let mut midi = config.midi.clone();
        if overrides.no_midi {
            midi.enabled = false;
        }
        let mut gamepad = config.gamepad.clone();
        if overrides.no_gamepad {
            gamepad.enabled = false;
        }
        let hub = overrides.workers.then(|| Hub::start(&midi, &osc, &gamepad));
        if osc.enabled && osc.all_interfaces {
            log::warn!(
                "OSC will listen on every network interface (port {}). Anyone on the network can send it commands.",
                osc.port
            );
        }
        let mut engine = Engine::default();
        engine.mappings = config.mappings.clone();
        engine.macros = config.macros.clone();
        engine.builtin_osc = osc.builtin;
        let writes = !overrides.read_only && kept;
        // What this Strobe would have written for what it read (D1265).
        let saver = writes
            .then(|| config.to_text())
            .and_then(|base| {
                base.map_err(|error| log::warn!("could not serialise show control: {error}"))
                    .ok()
            })
            .map(|base| Saver::start(path.clone(), Format::ShowControl, base));
        let mut feedback = FeedbackOut::default();
        feedback.configure(&osc, overrides.workers);
        let mut midi_feedback = MidiFeedbackOut::default();
        midi_feedback.configure(&midi, overrides.workers);
        Self {
            hub,
            engine,
            osc_saved: config.osc.clone(),
            osc,
            midi_saved: config.midi.clone(),
            midi,
            gamepad_saved: config.gamepad.clone(),
            gamepad,
            favs: config.favs.clone(),
            hotkeys: config.hotkeys.clone(),
            devices: Vec::new(),
            midi_note: None,
            pads: Vec::new(),
            pads_note: None,
            osc_state: OscState::Off,
            dropped: 0,
            problems: loaded.problems,
            activity: Activity::default(),
            learned: None,
            feedback,
            midi_feedback,
            started: now,
            drained: None,
            saver,
            path: writes.then_some(path),
            snapshot: config,
            debounce: Debounce::default(),
            events: Vec::with_capacity(MAX_PER_FRAME),
            evaluated: None,
            evaluations: 0,
        }
    }

    /// Whether the worker threads are running (they are not in screenshot
    /// mode).
    pub fn workers_running(&self) -> bool {
        self.hub.is_some()
    }

    /// The tempo a connected MIDI device's clock is sending now, if one is
    /// (P-20).
    pub fn midi_clock_bpm(&self) -> Option<f32> {
        self.hub
            .as_ref()
            .and_then(|hub| hub.midi_clock().bpm(std::time::Instant::now()))
    }

    /// The beat in the bar a MIDI Start or Song Position named since the
    /// last call (P-20).
    pub fn midi_clock_sync(&self) -> Option<f32> {
        self.hub
            .as_ref()
            .and_then(|hub| hub.midi_clock().take_sync())
    }

    /// Where in the bar a running MIDI clock is now, once a Start or Song
    /// Position has said (D1155).
    pub fn midi_clock_beat(&self) -> Option<f32> {
        self.hub
            .as_ref()
            .and_then(|hub| hub.midi_clock().beat_in_bar(std::time::Instant::now()))
    }

    /// The file this reads, and writes unless it is read-only.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    // ------------------------------------------------------------ the drain

    /// Runs the queued events through the mapper. Control writes land in
    /// `banks`; everything else is appended to `out`.
    pub fn drain(&mut self, banks: &mut strobe_io::Banks<'_>, now: Instant, out: &mut Vec<Output>) {
        let Some(hub) = self.hub.as_mut() else {
            return;
        };
        // Which controllers are encoders, so the hub sums their clicks
        // (D942). Nothing happens when the mappings have not changed.
        hub.sync_relative(&self.engine);
        let mut events = std::mem::take(&mut self.events);
        events.clear();
        hub.drain(MAX_PER_FRAME, &mut events);
        let at = now.duration_since(self.started).as_secs_f32();
        for event in events.drain(..) {
            match event {
                Event::Status(status) => self.status(status, at),
                Event::Input(input) => self.input(&input, banks, at, out),
            }
        }
        self.events = events;
        let since = self
            .drained
            .replace(now)
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        self.engine
            .tick(since.min(LONGEST_PUSH).as_secs_f32(), banks, out);
    }

    fn input(
        &mut self,
        input: &InputEvent,
        banks: &mut strobe_io::Banks<'_>,
        at: f32,
        out: &mut Vec<Output>,
    ) {
        // Two or three numbers to a whole pad or colour set its components
        // (D234); anything else is one source and one signal.
        let split = match input {
            InputEvent::Osc(message) => self.engine.components(message),
            InputEvent::Midi { .. } | InputEvent::Pad { .. } => None,
        };
        if let Some(parts) = split {
            let mut last = None;
            for (source, signal) in parts {
                let outcome = self.engine.handle(&source, signal, banks, out);
                last = Some((source, outcome));
            }
            if let Some((source, outcome)) = last {
                let text = input.describe();
                if self
                    .activity
                    .note(at, text.clone(), outcome.label(), Some(source))
                {
                    log::trace!("show control: {text}: {}", outcome.label());
                }
            }
            return;
        }
        let Some((source, signal)) = Source::of(input) else {
            return;
        };
        let outcome = self.engine.handle(&source, signal, banks, out);
        match &outcome {
            Outcome::Learned(index) => {
                self.learned = Some(*index);
                log::info!("learned {}", self.describe_mapping(*index));
            }
            Outcome::Conflict => log::info!(
                "learn: {} is already mapped; waiting for an answer",
                source.label()
            ),
            Outcome::Unmapped
            | Outcome::Applied(_)
            | Outcome::Waiting
            | Outcome::Unavailable(_)
            | Outcome::Ignored => {}
        }
        let text = input.describe();
        let result = outcome.label();
        if self
            .activity
            .note(at, text.clone(), result.clone(), Some(source))
        {
            log::trace!("show control: {text}: {result}");
        }
    }

    fn describe_mapping(&self, index: usize) -> String {
        self.engine
            .mappings
            .get(index)
            .map_or_else(String::new, strobe_io::Mapping::summary)
    }

    fn status(&mut self, status: Status, at: f32) {
        match status {
            Status::Devices(list) => self.devices = list,
            Status::DeviceFound(key) => {
                log::info!("MIDI: {key} connected");
                // The port feedback held for it belongs to before it left
                // (D1200).
                self.midi_feedback.device_changed(&key);
                // A controller that came after Strobe has not been lit yet.
                self.midi_feedback.differ.resend_device(&key);
                self.activity
                    .note(at, format!("MIDI: {key} connected"), String::new(), None);
            }
            Status::DeviceLost(key) => {
                log::warn!("MIDI: {key} disconnected");
                self.engine.device_lost(&key);
                self.midi_feedback.device_changed(&key);
                self.activity
                    .note(at, format!("MIDI: {key} disconnected"), String::new(), None);
            }
            Status::MidiUnavailable(why) => {
                if self.midi_note.as_deref() != Some(why.as_str()) {
                    log::info!("MIDI unavailable: {why}");
                }
                self.midi_note = Some(why);
            }
            Status::Pads(list) => {
                self.pads = list;
                self.pads_note = None;
            }
            Status::PadFound(key) => {
                log::info!("game controller: {key} connected");
                self.activity
                    .note(at, format!("{key} connected"), String::new(), None);
            }
            Status::PadLost(key) => {
                log::warn!("game controller: {key} disconnected");
                self.engine.pad_lost(&key);
                self.activity
                    .note(at, format!("{key} disconnected"), String::new(), None);
            }
            Status::PadsUnavailable(why) => {
                log::info!("game controllers unavailable: {why}");
                self.pads_note = Some(why);
            }
            Status::OscListening(addr) => {
                log::info!("OSC: listening on {addr}");
                self.osc_state = OscState::Listening(addr);
            }
            Status::OscStopped => self.osc_state = OscState::Off,
            Status::OscError(why) => {
                log::warn!("OSC: {why}");
                self.osc_state = OscState::Error(why);
            }
            Status::Dropped(total) => {
                if total != self.dropped {
                    log::warn!(
                        "show control: {total} input message(s) dropped so far (queue full)"
                    );
                }
                self.dropped = total;
            }
        }
        // A device list means MIDI works, whatever was said before.
        if !self.devices.is_empty() {
            self.midi_note = None;
        }
    }

    // ------------------------------------------------------------- settings

    /// Applies OSC settings the operator chose. Each one that differs from
    /// what runs is saved; the rest stay as saved, since what runs may be a
    /// command-line flag's: a change of port in a run with
    /// `--osc-all-interfaces` must not leave the next launch open to the
    /// network (D172, D1260).
    pub fn set_osc(&mut self, settings: OscSettings) {
        if settings.enabled && settings.all_interfaces && !self.osc.all_interfaces {
            log::warn!(
                "OSC will listen on every network interface (port {}). Anyone on the network can send it commands.",
                settings.port
            );
        }
        self.engine.builtin_osc = settings.builtin;
        self.feedback.configure(&settings, self.hub.is_some());
        choose_osc(&mut self.osc_saved, &self.osc, &settings);
        self.osc = settings;
        if let Some(hub) = &self.hub {
            hub.set_osc(&self.osc);
        }
    }

    /// Applies MIDI settings.
    pub fn set_midi(&mut self, settings: MidiSettings) {
        self.midi_saved = settings.clone();
        self.midi = settings;
        if let Some(hub) = &self.hub {
            hub.set_midi(&self.midi);
        }
        self.midi_feedback.configure(&self.midi, self.hub.is_some());
    }

    /// Switches one device on or off.
    pub fn set_device_enabled(&mut self, key: &str, enabled: bool) {
        // The device list belongs to both the saved and the running
        // settings; each keeps its own on/off for MIDI as a whole.
        for settings in [&mut self.midi_saved, &mut self.midi] {
            settings.disabled_devices.retain(|d| d != key);
            if !enabled {
                settings.disabled_devices.push(key.to_string());
            }
        }
        if let Some(hub) = &self.hub {
            hub.set_midi(&self.midi);
        }
        // Its faders are not heard while it is off, and can be anywhere when
        // it is back: each picks its control up again, as after a replug.
        // The worker closes a device switched off without saying it was
        // lost (D1191).
        if !enabled {
            self.engine.device_lost(key);
        }
    }

    /// Listens to game controllers, or stops.
    pub fn set_pads_enabled(&mut self, enabled: bool) {
        self.gamepad_saved.enabled = enabled;
        self.gamepad = self.gamepad_saved.clone();
        if let Some(hub) = &self.hub {
            hub.set_pads(&self.gamepad);
        }
    }

    /// Switches one game controller on or off.
    pub fn set_pad_enabled(&mut self, key: &str, enabled: bool) {
        for settings in [&mut self.gamepad_saved, &mut self.gamepad] {
            settings.disabled_devices.retain(|d| d != key);
            if !enabled {
                settings.disabled_devices.push(key.to_string());
            }
        }
        if let Some(hub) = &self.hub {
            hub.set_pads(&self.gamepad);
        }
        if !enabled {
            self.engine.pad_lost(key);
        }
    }

    /// Looks at the MIDI ports again now.
    pub fn rescan_midi(&self) {
        if let Some(hub) = &self.hub {
            hub.rescan_midi();
        }
    }

    // ------------------------------------------------------------- states

    /// [`Self::evaluate`], kept until a mapping, a macro, a fav slot, the
    /// preset names, learn or either bank's definitions change: what the
    /// macro strip and the MAP pane draw from every frame (D800). The same
    /// handle comes back while nothing has changed.
    pub fn evaluated(
        &mut self,
        scene: Option<&ControlBank>,
        meta: Option<&ControlBank>,
        presets: &[String],
    ) -> std::rc::Rc<Evaluated> {
        if let Some(kept) = &self.evaluated
            && kept.mappings == self.engine.mappings
            && kept.macros == self.engine.macros
            && kept.favs == self.favs
            && kept.presets.as_slice() == presets
            && kept.armed.as_ref() == self.engine.armed()
            && same_defs(kept.scene.as_ref(), scene)
            && same_defs(kept.meta.as_ref(), meta)
        {
            return std::rc::Rc::clone(&kept.evaluated);
        }
        let evaluated = std::rc::Rc::new(self.evaluate(scene, meta, presets));
        self.evaluations += 1;
        self.evaluated = Some(EvalCache {
            mappings: self.engine.mappings.clone(),
            macros: self.engine.macros.clone(),
            favs: self.favs.clone(),
            presets: presets.to_vec(),
            scene: scene.map(ControlBank::shared_defs),
            meta: meta.map(ControlBank::shared_defs),
            armed: self.engine.armed().cloned(),
            evaluated: std::rc::Rc::clone(&evaluated),
        });
        evaluated
    }

    /// Resolves every mapping and macro against `scene` and `meta` (the
    /// controls that are playing now) and layers the mapper's own states on
    /// top: disabled, learning, conflict. Nothing is guessed: a name that is
    /// not there is unavailable.
    pub fn evaluate(
        &self,
        scene: Option<&ControlBank>,
        meta: Option<&ControlBank>,
        presets: &[String],
    ) -> Evaluated {
        let known = |id: &str| CommandId::from_id(id).is_some_and(CommandId::mappable);
        let scope = Scope {
            scene,
            meta,
            macros: &self.engine.macros,
            favs: &self.favs,
            presets,
            command_known: &known,
        };
        let inspections = Arc::new(strobe_io::macros::inspect(&self.engine.macros, scene, meta));
        let conflicts = conflicting(&self.engine.mappings);
        let mappings = self
            .engine
            .mappings
            .iter()
            .enumerate()
            .map(|(index, mapping)| {
                if !mapping.enabled {
                    return layer(State::Disabled, "switched off");
                }
                if self.engine.is_relearning(index) {
                    return layer(State::Learning, "move a control or send a message");
                }
                if conflicts.get(index).copied().unwrap_or(false) {
                    return layer(
                        State::Conflict,
                        "another mapping answers to the same source",
                    );
                }
                resolve(&mapping.target, &scope)
            })
            .collect();
        let macros = self
            .engine
            .macros
            .all()
            .iter()
            .enumerate()
            .map(|(position, found)| {
                let target = Target::Macro { id: found.id };
                if !found.enabled {
                    return layer(State::Disabled, "switched off");
                }
                if self.engine.is_learning_target(&target) {
                    return layer(State::Learning, "move a control or send a message");
                }
                let clash = self.engine.mappings.iter().enumerate().any(|(index, m)| {
                    conflicts.get(index).copied().unwrap_or(false)
                        && (m.target == target || m.target == found.target)
                });
                if clash {
                    return layer(
                        State::Conflict,
                        "its source is also mapped to something else",
                    );
                }
                let resolution = resolve(&target, &scope);
                // Two macros writing one control fight (D713): said
                // whenever both would act now.
                let rivals = inspections
                    .get(position)
                    .map(|i| i.conflicts.as_slice())
                    .unwrap_or_default();
                if resolution.state == State::Resolved && !rivals.is_empty() {
                    let names: Vec<String> = rivals
                        .iter()
                        .filter_map(|id| self.engine.macros.get(*id))
                        .map(|m| format!("\"{}\"", m.name))
                        .collect();
                    return Resolution {
                        state: State::Conflict,
                        reason: format!("macro {} drives the same control", names.join(", ")),
                    };
                }
                resolution
            })
            .collect();
        Evaluated {
            mappings,
            macros,
            inspections,
        }
    }

    /// The mappings that drive macro `id`, directly or by naming the same
    /// thing the macro does.
    pub fn mappings_for_macro(&self, id: u32) -> impl Iterator<Item = &Mapping> {
        let own = self.engine.macros.get(id).map(|m| m.target.clone());
        self.engine
            .mappings
            .iter()
            .filter(move |m| m.target == Target::Macro { id } || Some(&m.target) == own.as_ref())
    }

    // ---------------------------------------------------------- persistence

    /// The settings as they would be written.
    fn current(&self) -> ShowControl {
        ShowControl {
            version: self.snapshot.version,
            osc: self.osc_saved.clone(),
            midi: self.midi_saved.clone(),
            gamepad: self.gamepad_saved.clone(),
            mappings: self.engine.mappings.clone(),
            macros: self.engine.macros.clone(),
            favs: self.favs.clone(),
            hotkeys: self.hotkeys.clone(),
            unknown: self.snapshot.unknown.clone(),
        }
    }

    /// Whether what is live differs from what was last written, compared
    /// without building a copy.
    fn changed(&self) -> bool {
        self.snapshot.osc != self.osc_saved
            || self.snapshot.midi != self.midi_saved
            || self.snapshot.gamepad != self.gamepad_saved
            || self.snapshot.mappings != self.engine.mappings
            || self.snapshot.macros != self.engine.macros
            || self.snapshot.favs != self.favs
            || self.snapshot.hotkeys != self.hotkeys
    }

    /// Called once per control-window frame: writes the file, off this
    /// thread, when changes have settled.
    pub fn persist(&mut self, now: Instant) {
        if self.saver.is_none() {
            return;
        }
        let changed = self.changed();
        // `changed` stays true until the write, so the debounce is told only
        // about the moment it first became true (otherwise it would never
        // be quiet).
        let newly = changed && !self.debounce.pending();
        if self.debounce.note(newly, now) {
            self.write();
        }
    }

    fn write(&mut self) {
        let current = self.current();
        match current.to_text() {
            Ok(text) => {
                if let Some(saver) = &self.saver {
                    saver.save(text);
                }
                self.snapshot = current;
            }
            Err(error) => log::warn!("could not serialise show control: {error}"),
        }
    }

    /// Writes anything pending, stops the workers and waits briefly for the
    /// writer.
    pub fn finish(mut self) {
        if self.saver.is_some() && self.changed() {
            self.write();
        }
        drop(self.hub.take());
        if let Some(saver) = self.saver.take() {
            saver.finish(FINISH_LIMIT);
        }
    }
}

/// Puts in `saved` the fields of `chosen` that differ from `running`.
fn choose_osc(saved: &mut OscSettings, running: &OscSettings, chosen: &OscSettings) {
    // Every field by name, so a new one is not forgotten here.
    let OscSettings {
        enabled,
        port,
        all_interfaces,
        builtin,
        feedback,
        feedback_host,
        feedback_port,
    } = chosen;
    fn field<T: PartialEq + Clone>(saved: &mut T, running: &T, chosen: &T) {
        if running != chosen {
            saved.clone_from(chosen);
        }
    }
    field(&mut saved.enabled, &running.enabled, enabled);
    field(&mut saved.port, &running.port, port);
    field(
        &mut saved.all_interfaces,
        &running.all_interfaces,
        all_interfaces,
    );
    field(&mut saved.builtin, &running.builtin, builtin);
    field(&mut saved.feedback, &running.feedback, feedback);
    field(
        &mut saved.feedback_host,
        &running.feedback_host,
        feedback_host,
    );
    field(
        &mut saved.feedback_port,
        &running.feedback_port,
        feedback_port,
    );
}

fn layer(state: State, reason: &str) -> Resolution {
    Resolution {
        state,
        reason: reason.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};
    use strobe_io::{Macro, Mapping, Target};

    fn dir(tag: &str) -> Result<PathBuf> {
        let dir = std::env::temp_dir().join(format!("strobe-remote-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    fn quiet() -> Overrides {
        Overrides {
            workers: false,
            ..Overrides::default()
        }
    }

    #[test]
    fn a_slow_host_lookup_does_not_stall_set_osc_and_the_note_updates_after() -> Result<()> {
        let dir = dir("slowlookup")?;
        let mut remote = Remote::new(&dir, &quiet(), Instant::now());
        // Loopback, so the feedback sender binds 127.0.0.1: a lookup that
        // resolved off this machine would bind every interface and make
        // Windows' firewall prompt for each new test binary (D503).
        let to: std::net::SocketAddr = "127.0.0.1:9000".parse()?;
        remote.feedback.resolver = Some(strobe_io::feedback::Resolver::new(move |_, _| {
            std::thread::sleep(std::time::Duration::from_secs(3));
            Ok(to)
        }));
        let settings = OscSettings {
            feedback: true,
            feedback_host: "tablet.local".to_string(),
            feedback_port: 9000,
            ..OscSettings::default()
        };
        let begun = Instant::now();
        remote.feedback.configure(&settings, true);
        assert!(
            begun.elapsed() < std::time::Duration::from_millis(50),
            "configure does not wait for the lookup"
        );
        assert!(
            remote.feedback.note.is_some(),
            "the pane is told it is looking"
        );
        let again = Instant::now();
        remote.feedback.configure(&settings, true);
        assert!(
            again.elapsed() < std::time::Duration::from_millis(50),
            "an unchanged host is not looked up again"
        );
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while remote.feedback.target().is_none() && Instant::now() < deadline {
            remote.feedback.poll_lookup(Instant::now());
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(remote.feedback.target(), Some(to), "the answer is used");
        assert!(remote.feedback.note.is_none(), "the note clears");
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn a_host_that_was_not_there_yet_is_looked_up_again() -> Result<()> {
        let dir = dir("latelookup")?;
        let mut remote = Remote::new(&dir, &quiet(), Instant::now());
        let to: std::net::SocketAddr = "127.0.0.1:9000".parse()?;
        // The tablet is not on the Wi-Fi when Strobe starts.
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let count = std::sync::Arc::clone(&asked);
        remote.feedback.resolver = Some(strobe_io::feedback::Resolver::new(move |host, _| {
            if count.fetch_add(1, std::sync::atomic::Ordering::AcqRel) == 0 {
                Err(format!("feedback host \"{host}\": no such host is known"))
            } else {
                Ok(to)
            }
        }));
        let settings = OscSettings {
            feedback: true,
            feedback_host: "tablet.local".to_string(),
            feedback_port: 9000,
            ..OscSettings::default()
        };
        remote.feedback.configure(&settings, true);
        let start = Instant::now();
        let deadline = start + std::time::Duration::from_secs(10);
        while remote.feedback.retry.is_none() && Instant::now() < deadline {
            remote.feedback.poll_lookup(start);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(
            remote.feedback.note.is_some(),
            "it says the name is unknown"
        );
        assert_eq!(remote.feedback.target(), None, "and sends nowhere");
        // Half a minute later it has joined.
        let later = start + std::time::Duration::from_secs(31);
        while remote.feedback.target().is_none() && Instant::now() < deadline {
            remote.feedback.poll_lookup(later);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(remote.feedback.target(), Some(to), "it is found then");
        assert!(remote.feedback.note.is_none(), "and the note clears");
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn a_lost_device_leaves_its_faders_to_pick_their_controls_up_again() -> Result<()> {
        use strobe_io::Takeover;
        let dir = dir("lost-device")?;
        let mut remote = Remote::new(&dir, &quiet(), Instant::now());
        let mut mapping = strobe_io::Mapping::new(
            strobe_io::Source::MidiCc {
                device: Some("pads".to_string()),
                channel: 1,
                controller: 7,
            },
            strobe_io::Target::control("speed"),
        );
        mapping.runtime.pickup.filter(Takeover::Pickup, 0.1, 0.1);
        assert!(mapping.runtime.pickup.engaged(), "the fader is driving");
        remote.engine.mappings.push(mapping);
        remote.status(Status::DeviceLost("pads".to_string()), 0.0);
        let driving = remote
            .engine
            .mappings
            .iter()
            .any(|mapping| mapping.runtime.pickup.engaged());
        std::fs::remove_dir_all(&dir)?;
        assert!(!driving, "unplugged, it no longer is");
        Ok(())
    }

    #[test]
    fn a_device_switched_off_leaves_its_faders_to_pick_their_controls_up_again() -> Result<()> {
        use strobe_io::Takeover;
        let dir = dir("off-device")?;
        let mut remote = Remote::new(&dir, &quiet(), Instant::now());
        let mut mapping = strobe_io::Mapping::new(
            strobe_io::Source::MidiCc {
                device: Some("pads".to_string()),
                channel: 1,
                controller: 7,
            },
            strobe_io::Target::control("speed"),
        );
        mapping.runtime.pickup.filter(Takeover::Pickup, 0.1, 0.1);
        remote.engine.mappings.push(mapping);
        remote.set_device_enabled("pads", false);
        // Moved to 0.9 while it was off, and switched on again.
        remote.set_device_enabled("pads", true);
        let jumped = remote
            .engine
            .mappings
            .first_mut()
            .and_then(|mapping| mapping.runtime.pickup.filter(Takeover::Pickup, 0.9, 0.1));
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(jumped, None, "the control does not jump to the fader");
        Ok(())
    }

    #[test]
    fn a_device_found_after_a_settled_differ_re_emits_its_mapped_values() -> Result<()> {
        let dir = dir("late-device")?;
        let mut remote = Remote::new(&dir, &quiet(), Instant::now());
        remote.engine.mappings.push(Mapping::new(
            Source::MidiCc {
                device: Some("faders".into()),
                channel: 1,
                controller: 7,
            },
            Target::control("speed"),
        ));
        let raw: strobe_scene::json::RawControl =
            serde_json::from_str(r#"{ "NAME": "speed", "TYPE": "slider" }"#)?;
        let scene = ControlBank::new(vec![strobe_scene::control::ControlDef::from_raw(&raw)?])?;
        let start = Instant::now();
        let step = std::time::Duration::from_millis(100);
        let collect = |remote: &mut Remote, at: Instant| {
            let out = &mut remote.midi_feedback;
            out.differ.collect(
                at,
                &remote.engine.mappings,
                &remote.engine.macros,
                (Some(&scene), None),
                strobe_io::Faders::default(),
                &mut out.out,
            );
            out.out.len()
        };
        assert_eq!(collect(&mut remote, start), 1, "shown once");
        assert_eq!(collect(&mut remote, start + step), 0, "settled");
        remote.status(Status::DeviceFound("faders".into()), 1.0);
        assert_eq!(
            collect(&mut remote, start + step * 2),
            1,
            "the controller that came late is sent its value"
        );
        Ok(())
    }

    #[test]
    fn two_controls_moved_together_make_two_lines() {
        let mut log = Activity::default();
        let cc = |controller| Source::MidiCc {
            device: Some("pad".into()),
            channel: 1,
            controller,
        };
        let mut new_lines = 0;
        for n in 0..100_u32 {
            let controller = if n % 2 == 0 { 7 } else { 8 };
            if log.note(
                1.0,
                format!("CC {controller} = {n}"),
                "applied".into(),
                Some(cc(controller)),
            ) {
                new_lines += 1;
            }
        }
        assert_eq!(log.len(), 2, "one line per source");
        assert_eq!(new_lines, 2, "only the first of each is a new line to log");
    }

    #[test]
    fn the_activity_log_folds_a_sweep_into_one_line_and_is_bounded() {
        let mut log = Activity::default();
        let cc = Source::MidiCc {
            device: Some("pad".into()),
            channel: 1,
            controller: 7,
        };
        for value in 0..50 {
            log.note(
                1.0,
                format!("CC 7 = {value}"),
                "applied".into(),
                Some(cc.clone()),
            );
        }
        assert_eq!(log.len(), 1, "one line");
        assert_eq!(log.lines().next().map(|l| l.count), Some(50), "counted");
        assert_eq!(
            log.lines().next().map(|l| l.text.as_str()),
            Some("CC 7 = 49"),
            "latest value"
        );
        log.note(2.0, "CC 7 = 3".into(), "unmapped".into(), Some(cc));
        assert_eq!(log.len(), 2, "a different result starts a new line");
        for n in 0..(LOG_LINES * 2) {
            log.note(3.0, format!("system {n}"), String::new(), None);
        }
        assert_eq!(log.len(), LOG_LINES, "bounded");
    }

    #[test]
    fn command_line_osc_settings_are_not_saved_but_the_panes_are() -> Result<()> {
        let dir = dir("overrides")?;
        let overrides = Overrides {
            osc: true,
            osc_port: Some(9123),
            osc_all_interfaces: true,
            read_only: true,
            ..quiet()
        };
        let remote = Remote::new(&dir, &overrides, Instant::now());
        assert!(
            remote.osc.enabled && remote.osc.all_interfaces,
            "running with the flags"
        );
        assert_eq!(remote.osc.port, 9123, "port");
        assert!(
            !remote.osc_saved.enabled && !remote.osc_saved.all_interfaces,
            "saved stays safe"
        );
        assert!(!remote.changed(), "and nothing is waiting to be written");
        let mut remote = remote;
        let mut chosen = remote.osc.clone();
        chosen.builtin = false;
        remote.set_osc(chosen);
        assert!(remote.changed(), "an explicit choice is saved");
        assert_eq!(
            remote.osc_saved,
            OscSettings {
                builtin: false,
                ..OscSettings::default()
            },
            "and only that: the next launch does not listen, on this port or on every interface, \
             because a flag did (D1260)"
        );
        assert!(
            remote.osc.all_interfaces && remote.osc.port == 9123,
            "the run goes on with its flags"
        );
        let mut chosen = remote.osc.clone();
        chosen.port = 9200;
        remote.set_osc(chosen);
        assert_eq!(remote.osc_saved.port, 9200, "a port chosen in the pane");
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn no_midi_on_the_command_line_is_not_saved() -> Result<()> {
        let dir = dir("nomidi")?;
        let overrides = Overrides {
            no_midi: true,
            read_only: true,
            ..quiet()
        };
        let mut remote = Remote::new(&dir, &overrides, Instant::now());
        assert!(!remote.midi.enabled, "off this run");
        assert!(
            remote.midi_saved.enabled,
            "but saved as the operator left it"
        );
        assert!(!remote.changed(), "so nothing is waiting to be written");
        remote.set_device_enabled("Thru", false);
        assert!(remote.changed(), "a choice made in the pane is saved");
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    /// Every saved part of show control, each changed from its default, is
    /// noticed, written at the end of the run and there at the next start.
    /// The literals name every field, so a new one does not compile until it
    /// is here (D1268).
    #[test]
    fn every_show_control_setting_survives_a_restart() -> Result<()> {
        let dir = dir("everything")?;
        let mut favs = FavSlots::default();
        favs.set(
            0,
            strobe_scene::preset::Fav {
                scene: "a".to_string(),
                preset: None,
            },
        );
        let wanted = ShowControl {
            version: ShowControl::default().version,
            osc: OscSettings {
                enabled: true,
                port: 9_100,
                all_interfaces: true,
                builtin: false,
                feedback: true,
                feedback_host: "localhost".to_string(),
                feedback_port: 9_200,
            },
            midi: MidiSettings {
                enabled: false,
                disabled_devices: vec!["Thru".to_string()],
                feedback: true,
            },
            gamepad: PadSettings {
                enabled: false,
                disabled_devices: vec!["DualSense".to_string()],
            },
            mappings: vec![Mapping::new(
                Source::Osc {
                    address: "/a".into(),
                },
                Target::meta("hue"),
            )],
            macros: {
                let mut macros = strobe_io::MacroSet::default();
                macros.add(Macro::new("Hue", Target::meta("hue")));
                macros
            },
            favs,
            hotkeys: std::iter::once(("blackout".to_string(), "Q".to_string())).collect(),
            unknown: strobe_io::config::Object::new(),
        };
        let plain = ShowControl::default();
        assert!(
            wanted.osc.enabled != plain.osc.enabled
                && wanted.osc.port != plain.osc.port
                && wanted.osc.all_interfaces != plain.osc.all_interfaces
                && wanted.osc.builtin != plain.osc.builtin
                && wanted.osc.feedback != plain.osc.feedback
                && wanted.osc.feedback_host != plain.osc.feedback_host
                && wanted.osc.feedback_port != plain.osc.feedback_port
                && wanted.midi.enabled != plain.midi.enabled
                && wanted.midi.feedback != plain.midi.feedback
                && wanted.gamepad.enabled != plain.gamepad.enabled
                && wanted.macros != plain.macros
                && wanted.favs != plain.favs,
            "nothing here is a default"
        );
        // One at a time: each alone is enough to be saved at the end.
        type Change = fn(&mut Remote, &ShowControl);
        let changes: [Change; 7] = [
            |remote, wanted| remote.set_osc(wanted.osc.clone()),
            |remote, wanted| remote.set_midi(wanted.midi.clone()),
            |remote, wanted| {
                remote.set_pads_enabled(wanted.gamepad.enabled);
                remote.set_pad_enabled("DualSense", false);
            },
            |remote, wanted| remote.engine.mappings.clone_from(&wanted.mappings),
            |remote, wanted| remote.engine.macros.clone_from(&wanted.macros),
            |remote, wanted| remote.favs.clone_from(&wanted.favs),
            |remote, wanted| remote.hotkeys.clone_from(&wanted.hotkeys),
        ];
        for change in changes {
            let mut remote = Remote::new(&dir, &quiet(), Instant::now());
            change(&mut remote, &wanted);
            remote.finish();
        }
        let remote = Remote::new(&dir, &quiet(), Instant::now());
        let read = remote.current();
        assert_eq!(read, wanted, "all of it is back");
        assert!(
            remote.osc == wanted.osc
                && remote.midi == wanted.midi
                && remote.gamepad == wanted.gamepad,
            "and in effect"
        );
        remote.finish();
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn edits_are_written_once_they_settle_and_read_back() -> Result<()> {
        let dir = dir("persist")?;
        let start = Instant::now();
        let mut remote = Remote::new(&dir, &quiet(), start);
        remote.persist(start);
        remote.engine.mappings.push(Mapping::new(
            Source::Osc {
                address: "/a".into(),
            },
            Target::meta("hue"),
        ));
        remote.persist(start + Duration::from_millis(10));
        assert!(
            !dir.join(FILE).exists(),
            "not yet: the edit has not settled"
        );
        remote.persist(start + Duration::from_secs(2));
        remote.finish();
        let loaded = ShowControl::load(&dir.join(FILE));
        assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
        assert_eq!(loaded.config.mappings.len(), 1, "the mapping was saved");
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_file_with_a_bad_mapping_is_kept_as_a_backup_before_it_is_rewritten() -> Result<()> {
        let dir = dir("backup")?;
        let text = r#"{ "mappings": [ { "source": { "kind": "bogus" }, "target": { "kind": "cue", "number": 1 } } ] }"#;
        std::fs::write(dir.join(FILE), text)?;
        let remote = Remote::new(&dir, &quiet(), Instant::now());
        assert_eq!(remote.problems.len(), 1, "reported");
        let backup = dir.join(format!("{FILE}.bak"));
        assert_eq!(
            std::fs::read_to_string(&backup)?,
            text,
            "the original is kept"
        );
        remote.finish();
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_file_that_is_not_json_is_kept_untouched_with_a_backup_and_a_notice() -> Result<()> {
        let dir = dir("notjson")?;
        let text = "{ this is not json";
        std::fs::write(dir.join(FILE), text)?;
        let remote = Remote::new(&dir, &quiet(), Instant::now());
        assert!(!remote.problems.is_empty(), "reported");
        assert_eq!(
            std::fs::read_to_string(dir.join(format!("{FILE}.bak")))?,
            text,
            "the backup holds the original"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join(FILE))?,
            text,
            "the file is byte-identical after load"
        );
        let told = strobe_diag::failure::recent(50)
            .iter()
            .any(|f| f.phase() == "show-control");
        assert!(told, "the operator notice was raised");
        remote.finish();
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_second_bad_file_is_kept_even_with_an_older_backup_there() -> Result<()> {
        let dir = dir("backup2")?;
        let old = r#"{ "mappings": [ { "source": { "kind": "old" } } ] }"#;
        let text = r#"{ "mappings": [ { "source": { "kind": "bogus" }, "target": { "kind": "cue", "number": 7 } } ] }"#;
        std::fs::write(dir.join(format!("{FILE}.bak")), old)?;
        std::fs::write(dir.join(FILE), text)?;
        let start = Instant::now();
        let mut remote = Remote::new(&dir, &quiet(), start);
        // An edit this run, so the file is written.
        remote.engine.mappings.push(Mapping::new(
            Source::Osc {
                address: "/a".into(),
            },
            Target::meta("hue"),
        ));
        remote.persist(start + Duration::from_secs(10));
        remote.finish();
        let mut kept = Vec::new();
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            if std::fs::read_to_string(&path).is_ok_and(|held| held == text) {
                kept.push(path);
            }
        }
        std::fs::remove_dir_all(&dir)?;
        assert!(
            !kept.is_empty(),
            "the mappings in the second bad file are kept somewhere before a rewrite"
        );
        Ok(())
    }

    #[test]
    fn a_read_only_remote_never_writes() -> Result<()> {
        let dir = dir("readonly")?;
        let overrides = Overrides {
            read_only: true,
            ..quiet()
        };
        let start = Instant::now();
        let mut remote = Remote::new(&dir, &overrides, start);
        remote.engine.mappings.push(Mapping::new(
            Source::Osc {
                address: "/a".into(),
            },
            Target::meta("hue"),
        ));
        remote.persist(start + Duration::from_secs(10));
        remote.finish();
        assert!(!dir.join(FILE).exists(), "nothing written");
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn the_macro_inspection_is_made_again_only_when_what_it_reads_changes() -> Result<()> {
        let dir = dir("inspect-cache")?;
        let mut remote = Remote::new(&dir, &quiet(), Instant::now());
        remote
            .engine
            .macros
            .add(Macro::new("Speed", Target::control("speed")));
        let raw: strobe_scene::json::RawControl =
            serde_json::from_str(r#"{ "NAME": "speed", "TYPE": "slider" }"#)?;
        let scene = ControlBank::new(vec![strobe_scene::control::ControlDef::from_raw(&raw)?])?;
        for _ in 0..10 {
            remote.evaluated(Some(&scene), None, &[]);
        }
        assert_eq!(remote.evaluations, 1, "ten frames, one inspection");
        let rival = remote
            .engine
            .macros
            .add(Macro::new("Also speed", Target::control("speed")));
        let eval = remote.evaluated(Some(&scene), None, &[]);
        assert_eq!(remote.evaluations, 2, "a new macro is inspected");
        assert!(
            eval.inspections
                .first()
                .is_some_and(|i| i.conflicts == [rival]),
            "and the new conflict is seen: {:?}",
            eval.inspections
        );
        remote.evaluated(None, None, &[]);
        assert_eq!(remote.evaluations, 3, "a scene change is inspected");
        remote.evaluated(None, None, &[]);
        assert_eq!(remote.evaluations, 3, "and kept");
        remote.finish();
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_remote_without_workers_drains_nothing_and_does_not_fail() -> Result<()> {
        let dir = dir("noworkers")?;
        let mut remote = Remote::new(&dir, &quiet(), Instant::now());
        assert!(!remote.workers_running(), "no workers");
        let mut banks = strobe_io::Banks {
            scene: None,
            meta: None,
        };
        let mut out = Vec::new();
        remote.drain(&mut banks, Instant::now(), &mut out);
        assert!(out.is_empty(), "nothing");
        remote.finish();
        std::fs::remove_dir_all(&dir).map_err(|e| anyhow!(e))?;
        Ok(())
    }
    #[test]
    fn the_evaluation_is_kept_until_what_it_depends_on_changes() -> Result<()> {
        use strobe_io::Macro;
        let dir = dir("evaluated-cache")?;
        let mut remote = Remote::new(&dir, &quiet(), Instant::now());
        remote
            .engine
            .macros
            .add(Macro::new("Speed", Target::control("speed")));
        let raw: strobe_scene::json::RawControl =
            serde_json::from_str(r#"{ "NAME": "speed", "TYPE": "slider" }"#)?;
        let def = strobe_scene::control::ControlDef::from_raw(&raw)?;
        let mut scene = ControlBank::new(vec![def.clone()])?;
        let first = remote.evaluated(Some(&scene), None, &[]);
        // A value moving is not a change to what resolves.
        scene.set(0, Some(0), &[0.7]);
        let again = remote.evaluated(Some(&scene), None, &[]);
        assert!(
            std::rc::Rc::ptr_eq(&first, &again),
            "nothing it depends on changed, so the same evaluation"
        );
        let other_scene = ControlBank::new(vec![def])?;
        let rebuilt = remote.evaluated(Some(&other_scene), None, &[]);
        assert!(
            !std::rc::Rc::ptr_eq(&first, &rebuilt),
            "another scene's bank is evaluated afresh"
        );
        remote
            .engine
            .macros
            .add(Macro::new("Warp", Target::control("warp")));
        let added = remote.evaluated(Some(&other_scene), None, &[]);
        assert_eq!(added.macros.len(), 2, "a new macro is evaluated");
        assert_eq!(
            added.macros.get(1).map(|r| r.state),
            Some(State::Unavailable),
            "and found missing"
        );
        let presets = vec!["Peak".to_string()];
        let with_presets = remote.evaluated(Some(&other_scene), None, &presets);
        assert!(
            !std::rc::Rc::ptr_eq(&added, &with_presets),
            "new preset names are a change"
        );
        remote.engine.arm_new(Target::Macro {
            id: remote.engine.macros.all().first().map_or(0, |m| m.id),
        });
        let armed = remote.evaluated(Some(&other_scene), None, &presets);
        assert!(
            !std::rc::Rc::ptr_eq(&with_presets, &armed),
            "arming learn is a change"
        );
        assert_eq!(
            armed.macros.first().map(|r| r.state),
            Some(State::Learning),
            "and the macro shows it is learning"
        );
        remote.engine.cancel_learn();
        let unarmed = remote.evaluated(Some(&other_scene), None, &presets);
        assert!(
            !std::rc::Rc::ptr_eq(&armed, &unarmed),
            "cancelling learn is a change"
        );
        remote.favs.set(
            0,
            strobe_scene::preset::Fav {
                scene: "aurora".into(),
                preset: None,
            },
        );
        let with_fav = remote.evaluated(Some(&other_scene), None, &presets);
        assert!(
            !std::rc::Rc::ptr_eq(&unarmed, &with_fav),
            "a fav slot filled is a change"
        );
        let still = remote.evaluated(Some(&other_scene), None, &presets);
        assert!(
            std::rc::Rc::ptr_eq(&with_fav, &still),
            "and with nothing more changed, kept again"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn macro_states_and_order_come_back_after_a_restart() -> Result<()> {
        use strobe_io::Macro;
        let dir = dir("macro-states")?;
        let mut remote = Remote::new(&dir, &quiet(), Instant::now());
        remote
            .engine
            .macros
            .add(Macro::new("Speed", Target::control("speed")));
        remote
            .engine
            .macros
            .add(Macro::new("Gone", Target::control("warp")));
        let rival = remote
            .engine
            .macros
            .add(Macro::new("Also speed", Target::control("velocity")));
        remote
            .engine
            .macros
            .set_aliases(rival, vec!["speed".into()]);
        // Dragged to the top.
        remote.engine.macros.move_to(rival, 0);
        remote.finish();

        let remote = Remote::new(&dir, &quiet(), Instant::now());
        let names: Vec<&str> = remote
            .engine
            .macros
            .all()
            .iter()
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(names, vec!["Also speed", "Speed", "Gone"], "the order");
        let raw: strobe_scene::json::RawControl =
            serde_json::from_str(r#"{ "NAME": "speed", "TYPE": "slider" }"#)?;
        let scene = ControlBank::new(vec![strobe_scene::control::ControlDef::from_raw(&raw)?])?;
        let states: Vec<State> = remote
            .evaluate(Some(&scene), None, &[])
            .macros
            .iter()
            .map(|r| r.state)
            .collect();
        assert_eq!(
            states,
            vec![State::Conflict, State::Conflict, State::Unavailable],
            "the two on one control conflict; the missing one is kept, unavailable"
        );
        let idle: Vec<State> = remote
            .evaluate(None, None, &[])
            .macros
            .iter()
            .map(|r| r.state)
            .collect();
        assert!(
            idle.iter().all(|s| *s == State::Unavailable),
            "with no scene none conflicts and none is dropped: {idle:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// A pad a test plays.
    struct Script(std::sync::mpsc::Receiver<strobe_io::pad_worker::DriverEvent>);

    impl strobe_io::pad_worker::Driver for Script {
        fn next(&mut self, wait: Duration) -> Option<strobe_io::pad_worker::DriverEvent> {
            self.0.recv_timeout(wait).ok()
        }
    }

    /// Show control hearing a pad that `play` moves, from the file in `dir`.
    fn with_pad(
        dir: &Path,
    ) -> (
        Remote,
        std::sync::mpsc::Sender<strobe_io::pad_worker::DriverEvent>,
    ) {
        let (play, script) = std::sync::mpsc::channel();
        let mut script = Some(script);
        let mut remote = Remote::new(dir, &quiet(), Instant::now());
        let midi = MidiSettings {
            enabled: false,
            ..MidiSettings::default()
        };
        remote.hub = Some(Hub::start_with(
            &midi,
            &OscSettings::default(),
            &PadSettings::default(),
            Box::new(move || {
                script
                    .take()
                    .map(|s| Box::new(Script(s)) as Box<dyn strobe_io::pad_worker::Driver>)
                    .ok_or_else(|| "started twice".to_string())
            }),
        ));
        (remote, play)
    }

    fn one_slider() -> Result<ControlBank> {
        let raw: strobe_scene::json::RawControl =
            serde_json::from_str(r#"{ "NAME": "speed", "TYPE": "slider", "MAX": 10 }"#)?;
        let def = strobe_scene::control::ControlDef::from_raw(&raw)?;
        Ok(ControlBank::new(vec![def])?)
    }

    /// Frames until `done`, a sixtieth of a second apart on a clock of
    /// their own; an error after five real seconds.
    fn frames(
        remote: &mut Remote,
        bank: &mut ControlBank,
        clock: &mut Instant,
        mut done: impl FnMut(&Remote, &ControlBank) -> bool,
    ) -> Result<()> {
        let limit = Instant::now() + Duration::from_secs(5);
        while !done(remote, bank) {
            if Instant::now() > limit {
                return Err(anyhow!("it never came"));
            }
            *clock += Duration::from_micros(16_667);
            let mut banks = strobe_io::Banks {
                scene: Some(bank),
                meta: None,
            };
            remote.drain(&mut banks, *clock, &mut Vec::new());
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }

    #[test]
    fn a_pad_is_learned_saved_unplugged_and_works_again_when_it_is_back() -> Result<()> {
        use strobe_io::pad_worker::DriverEvent;
        use strobe_io::{PadAxis, PadButton};
        let dir = dir("gamepad")?;
        let (mut remote, play) = with_pad(&dir);
        let mut bank = one_slider()?;
        let mut clock = Instant::now();
        let connect = |pad| DriverEvent::Connected {
            pad,
            name: "DualSense".to_string(),
        };
        let push = |pad, value| DriverEvent::Axis {
            pad,
            axis: PadAxis::LeftX,
            value,
        };
        let target = |bank: &ControlBank| bank.target(0).map_or(-1.0, |v| v[0]);

        // Learned by pushing the stick, which then moves the slider while it
        // is held, though nothing more is said.
        remote.engine.arm_new(Target::control("speed"));
        play.send(connect(0))?;
        play.send(push(0, 0.8))?;
        frames(&mut remote, &mut bank, &mut clock, |r, _| {
            r.learned.is_some()
        })?;
        assert_eq!(remote.pads.len(), 1, "listed: {:?}", remote.pads);
        play.send(push(0, 1.0))?;
        frames(&mut remote, &mut bank, &mut clock, |_, b| target(b) > 2.0)?;

        // Pulled out while it is pushed: it stops there.
        play.send(DriverEvent::Disconnected { pad: 0 })?;
        frames(&mut remote, &mut bank, &mut clock, |r, _| r.pads.is_empty())?;
        let at = target(&bank);
        for _ in 0..30 {
            frames(&mut remote, &mut bank, &mut clock, |_, _| true)?;
            clock += Duration::from_millis(16);
            let mut banks = strobe_io::Banks {
                scene: Some(&mut bank),
                meta: None,
            };
            remote.drain(&mut banks, clock, &mut Vec::new());
        }
        assert_eq!(target(&bank), at, "nothing runs on");
        assert_eq!(remote.engine.mappings.len(), 1, "the mapping stays");

        // Back in another socket, with nothing restarted.
        play.send(connect(4))?;
        play.send(push(4, -1.0))?;
        frames(&mut remote, &mut bank, &mut clock, |_, b| target(b) < at)?;
        play.send(DriverEvent::Button {
            pad: 4,
            button: PadButton::South,
            down: true,
        })?;
        frames(&mut remote, &mut bank, &mut clock, |r, _| {
            r.activity.lines().any(|l| l.text.contains("South"))
        })?;

        // The file it writes brings the mapping back with no pad there.
        remote.finish();
        let again = Remote::new(&dir, &quiet(), Instant::now());
        assert!(again.problems.is_empty(), "{:?}", again.problems);
        assert_eq!(again.engine.mappings.len(), 1, "saved");
        assert_eq!(
            again.engine.mappings[0].source,
            Source::PadAxis {
                device: Some("DualSense".into()),
                axis: PadAxis::LeftX
            },
            "for this pad"
        );
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_held_stick_costs_a_frame_no_allocation() -> Result<()> {
        use strobe_io::{PadAxis, Signal};
        let mut bank = one_slider()?;
        let mut engine = Engine::default();
        let source = Source::PadAxis {
            device: None,
            axis: PadAxis::LeftX,
        };
        let mut mapping = Mapping::new(source.clone(), Target::control("speed"));
        mapping.speed = 0.01;
        engine.mappings.push(mapping);
        let mut banks = strobe_io::Banks {
            scene: Some(&mut bank),
            meta: None,
        };
        let mut out = Vec::new();
        engine.handle(&source, Signal::Push(1.0), &mut banks, &mut out);
        let counted = allocation_counter::measure(|| {
            for _ in 0..1000 {
                engine.tick(0.016, &mut banks, &mut out);
            }
        });
        assert_eq!(counted.count_total, 0, "a thousand frames");
        assert!(bank.target(0).is_some_and(|v| v[0] > 0.0), "and it moved");
        Ok(())
    }

    #[test]
    fn no_gamepad_on_the_command_line_is_not_saved() -> Result<()> {
        let dir = dir("nogamepad")?;
        let overrides = Overrides {
            no_gamepad: true,
            ..quiet()
        };
        let remote = Remote::new(&dir, &overrides, Instant::now());
        assert!(!remote.gamepad.enabled, "off this run");
        assert!(remote.current().gamepad.enabled, "on in the file");
        remote.finish();
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}

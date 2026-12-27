// ============================================================================
// Module:       strobe_io::engine
// Description:  The mapper: takes a source and a signal, finds the mappings
//               (and the built-in OSC addresses) that answer to it, and
//               drives the control banks or hands back commands. Also learn.
//
// Dependencies: strobe-scene (ControlBank); crate::{event, mapping, macros,
//               target, osc}
// ============================================================================

//! The mapper (D173, D174).
//!
//! [`Engine::handle`] is the whole of show control as seen from the frame
//! loop: the app drains its queue once per scene frame and passes each
//! message here with the two [`Banks`]. Controls are written through
//! [`ControlBank`] (`set_normalized`, `press`), never around it, so a
//! toggle snaps, a bang counts presses, a dropdown rounds, a smoothed
//! control eases and a speed control integrates exactly as when the
//! inspector or a script writes them. Everything that is not a control
//! (a command, a cue, a fav slot, a preset) comes back as an [`Output`] for
//! the app to carry out through the same actions its buttons use.
//!
//! ## What a message does
//!
//! 1. If a target is armed for **learn**, the first usable message binds to
//!    it ([`Engine::arm_new`], [`Engine::arm_relearn`]) instead of driving
//!    anything, unless its source is already mapped to something else, which
//!    is a [`Outcome::Conflict`] the operator answers.
//! 2. Otherwise every enabled mapping whose source matches is driven. A
//!    target that is not in the playing scene is skipped and reported as
//!    unavailable: not an error, not a log line per message.
//! 3. An OSC address no mapping claims falls back to the built-in
//!    `/strobe/...` space ([`crate::osc::builtin_target`]) when that is on.
//!
//! A stick held over sends nothing, but goes on moving its control:
//! [`Engine::tick`], once per frame, is that (D1322).
//!
//! What a signal does to what kind of control:
//!
//! | Control | Analog (fader, knob) | Button (pad, key) |
//! |---|---|---|
//! | slider, knob, XY, colour component | position through range, curve, invert; soft takeover | toggle: flips between range ends; momentary: follows |
//! | toggle | on above the threshold | toggle: flips; momentary: follows |
//! | bang | presses when it crosses the threshold | presses |
//! | dropdown | position picks the option | steps to the next option |
//! | command, cue, fav slot, preset | fires when it crosses the threshold | fires on press |
//!
//! A game controller's stick or trigger (D1321) is sprung, so it is a fader
//! to a control with a position and a **button** to anything else: pushed
//! past the threshold it presses, let go it releases. A stick presses up or
//! to the right, and down or to the left when its mapping is inverted. On a
//! dropdown each push steps to the next option or the one before.

use crate::event::{Arg, OscMessage, Signal, Source};
use crate::macros::MacroSet;
use crate::mapping::{ButtonMode, Cfg, Mapping, Runtime, find_conflict, pairs};
use crate::osc;
use crate::takeover::{TOLERANCE, Takeover};
use crate::target::{BankId, ControlRef, Flat, Target, WindowEdge, flatten, locate_control};
use strobe_scene::control::{ControlBank, ControlKind};

/// The two banks a message can write to.
pub struct Banks<'a> {
    /// The playing scene's controls, if a scene is playing.
    pub scene: Option<&'a mut ControlBank>,
    /// The meta controls.
    pub meta: Option<&'a mut ControlBank>,
}

/// Something for the app to do, that is not a control write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    /// Run the command with this id.
    Command(String),
    /// Jump to this cue, numbered from 1.
    Cue(u32),
    /// Recall this fav slot, numbered from 1.
    FavSlot(u8),
    /// Recall this preset of the playing scene.
    Preset(String),
    /// Set the staged deck's fader to this fraction of `u16::MAX` (U-32).
    DeckMix(u16),
    /// Change how the staged deck's picture is laid over the live one
    /// (D1327).
    DeckMode(Pick),
    /// Put this edge of the frequency window at this fraction of
    /// `u16::MAX` between its lowest and highest frequency (D1331).
    Window(WindowEdge, u16),
    /// Default or randomize a bank, a group or a control (D247); the app
    /// carries it out with [`crate::ControlAction::apply`], since the
    /// randomness is the app's.
    Action(crate::ControlAction),
}

/// Which of a list of choices a controller asked for. The list is the app's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// The choice at this fraction of `u16::MAX` along the list.
    At(u16),
    /// This many choices on (back when negative), around the ends.
    Step(i32),
}

impl Pick {
    /// The index of the choice in a list of `count`, from the one at
    /// `current`. A list of none is index 0.
    pub fn index(self, current: usize, count: usize) -> usize {
        let last = count.saturating_sub(1);
        match self {
            Self::At(position) => {
                (f32::from(position) / f32::from(u16::MAX) * last as f32).round() as usize
            }
            Self::Step(by) => {
                let count = count.max(1) as i64;
                (current as i64 + i64::from(by)).rem_euclid(count) as usize
            }
        }
    }
}

/// What one message amounted to, for the activity monitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing is mapped to it.
    Unmapped,
    /// It drove this many targets.
    Applied(usize),
    /// A fader is waiting to pick its control up.
    Waiting,
    /// It was mapped, but the target is not in what is playing.
    Unavailable(String),
    /// Learn bound it, as the mapping at this index.
    Learned(usize),
    /// Learn found its source already in use; the operator must choose.
    Conflict,
    /// Learn is armed and this message cannot be learned (a note off).
    Ignored,
}

impl Outcome {
    /// A short phrase for the monitor's row.
    pub fn label(&self) -> String {
        match self {
            Self::Unmapped => "unmapped".to_string(),
            Self::Applied(1) => "applied".to_string(),
            Self::Applied(0) => "no change".to_string(),
            Self::Applied(n) => format!("applied to {n}"),
            Self::Waiting => "waiting for pickup".to_string(),
            Self::Unavailable(why) => format!("unavailable: {why}"),
            Self::Learned(_) => "learned".to_string(),
            Self::Conflict => "already mapped".to_string(),
            Self::Ignored => "ignored while learning".to_string(),
        }
    }
}

/// What learn is waiting to bind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Armed {
    /// A new mapping to this target.
    New(Target),
    /// A new source for the mapping at this index.
    Relearn(usize),
}

/// Both directions of a stick, and the part of an XY pad each drives.
type WholeStick = [(Source, Target); 2];

/// A learned source that is already mapped, waiting for an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// The source that was heard.
    pub source: Source,
    /// The mapping it is already bound to.
    pub existing: usize,
    /// What it was going to be bound to.
    pub armed: Armed,
    /// Both directions of the stick, when it was going to drive a whole XY
    /// pad (D1324).
    stick: Option<Box<WholeStick>>,
}

/// Where the continuous targets that are no control are, each `0..=1` and
/// `None` while the app has not said: the engine's pickup and the MIDI
/// feedback both measure against them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Faders {
    /// The staged deck's fader, 0 live to 1 staged.
    pub deck: Option<f32>,
    /// The staged deck's blend mode, its place along the modes. Only the
    /// feedback reads it: a mode is chosen, not picked up.
    pub deck_mode: Option<f32>,
    /// The frequency window's low and high edge.
    pub window: [Option<f32>; 2],
}

impl Faders {
    /// Where one edge of the frequency window is.
    pub fn window(&self, edge: WindowEdge) -> Option<f32> {
        let [low, high] = self.window;
        match edge {
            WindowEdge::Low => low,
            WindowEdge::High => high,
        }
    }

    fn window_mut(&mut self, edge: WindowEdge) -> &mut Option<f32> {
        let [low, high] = &mut self.window;
        match edge {
            WindowEdge::Low => low,
            WindowEdge::High => high,
        }
    }
}

/// The mapper: mappings, macros and the learn state.
#[derive(Clone, Debug)]
pub struct Engine {
    /// The mappings, in the order the operator sees them.
    pub mappings: Vec<Mapping>,
    /// The Performance Macros.
    pub macros: MacroSet,
    /// Answer `/strobe/...` OSC addresses that no mapping claims.
    pub builtin_osc: bool,
    learn: Option<Armed>,
    conflict: Option<Conflict>,
    /// Each macro key's button state (D228), by macro id.
    keys: Vec<(u32, Runtime)>,
    /// Where the staged deck's fader and the frequency window's edges are,
    /// as the app last said and as this engine has moved them since
    /// ([`Self::set_faders`], D1191).
    faders: Faders,
}

impl Default for Engine {
    fn default() -> Self {
        Self {
            mappings: Vec::new(),
            macros: MacroSet::default(),
            builtin_osc: true,
            learn: None,
            conflict: None,
            keys: Vec::new(),
            faders: Faders::default(),
        }
    }
}

impl Engine {
    /// Tells the engine where the staged deck's fader and the frequency
    /// window's edges are, before the frame's messages are handled: a
    /// hardware fader mapped to one with pickup is ignored until it reaches that position,
    /// as one mapped to a control is (D1191). The mix goes back to 0 at every
    /// Take while the fader stays at the top, and the next scene staged
    /// would otherwise be thrown onto the output by the fader's first
    /// message. `None`, the start, follows the fader at once.
    pub fn set_faders(&mut self, faders: Faders) {
        self.faders = faders;
    }

    // ------------------------------------------------------------- learn

    /// Arms learn for a new mapping to `target`. The next usable message
    /// binds.
    pub fn arm_new(&mut self, target: Target) {
        self.conflict = None;
        self.still();
        self.learn = Some(Armed::New(target));
    }

    /// Arms learn to replace the source of mapping `index`.
    pub fn arm_relearn(&mut self, index: usize) {
        self.conflict = None;
        self.still();
        if index < self.mappings.len() {
            self.learn = Some(Armed::Relearn(index));
        }
    }

    /// Stops what every stick is pushing until it moves again: while learn
    /// waits nothing hears a stick let go.
    fn still(&mut self) {
        for mapping in &mut self.mappings {
            mapping.runtime.push = 0.0;
        }
    }

    /// Turns learn off, and drops an unanswered conflict.
    pub fn cancel_learn(&mut self) {
        self.learn = None;
        self.conflict = None;
    }

    /// What learn is waiting for.
    pub fn armed(&self) -> Option<&Armed> {
        self.learn.as_ref()
    }

    /// Whether learn is armed for a new mapping to exactly `target`.
    pub fn is_learning_target(&self, target: &Target) -> bool {
        matches!(&self.learn, Some(Armed::New(armed)) if armed == target)
    }

    /// Whether learn is armed for mapping `index`'s source.
    pub fn is_relearning(&self, index: usize) -> bool {
        matches!(&self.learn, Some(Armed::Relearn(i)) if *i == index)
    }

    /// The unanswered conflict, if the last learn found one.
    pub fn conflict(&self) -> Option<&Conflict> {
        self.conflict.as_ref()
    }

    /// Answers a conflict. `replace` removes the mappings that held the
    /// source and binds it as asked; otherwise nothing changes. Returns the
    /// bound mapping's index.
    pub fn resolve_conflict(&mut self, replace: bool) -> Option<usize> {
        let conflict = self.conflict.take()?;
        if !replace {
            return None;
        }
        if let Some(stick) = conflict.stick {
            self.mappings.retain(|m| {
                !m.enabled
                    || stick
                        .iter()
                        .all(|(source, target)| !m.source.overlaps(source) || m.target == *target)
            });
            return Some(self.bind_stick(*stick));
        }
        let keep = match &conflict.armed {
            Armed::Relearn(i) => Some(*i),
            Armed::New(_) => None,
        };
        let pair = pairs(&self.mappings, keep);
        let doomed: Vec<usize> = self
            .mappings
            .iter()
            .enumerate()
            .filter(|(i, m)| Some(*i) != keep && m.enabled && m.shares(&conflict.source, pair))
            .map(|(i, _)| i)
            .collect();
        let armed = match conflict.armed {
            Armed::Relearn(i) => Armed::Relearn(i - doomed.iter().filter(|d| **d < i).count()),
            new @ Armed::New(_) => new,
        };
        for index in doomed.into_iter().rev() {
            self.mappings.remove(index);
        }
        Some(self.bind(armed, conflict.source))
    }

    fn bind(&mut self, armed: Armed, source: Source) -> usize {
        match armed {
            Armed::New(target) => {
                let mut mapping = Mapping::new(source, target);
                if jumps(&mapping.source) {
                    mapping.takeover = Takeover::Jump;
                }
                self.mappings.push(mapping);
                self.mappings.len() - 1
            }
            Armed::Relearn(index) => {
                if let Some(mapping) = self.mappings.get_mut(index) {
                    if jumps(&source) && !jumps(&mapping.source) {
                        mapping.takeover = Takeover::Jump;
                    }
                    mapping.source = source;
                    mapping.runtime = Runtime::default();
                }
                index
            }
        }
    }

    /// What learning `source` for `armed` means when `source` is one
    /// direction of a stick and the target is a whole XY pad: the stick
    /// drives the pad, across and up (D1324). `None` for anything else.
    fn whole_stick(&self, armed: &Armed, source: &Source, banks: &Banks<'_>) -> Option<WholeStick> {
        let (Armed::New(target), Source::PadAxis { device, axis }) = (armed, source) else {
            return None;
        };
        let [across, up] = axis.stick()?;
        let part = |component| match target {
            Target::Control {
                name,
                component: None,
            } => Some(Target::Control {
                name: name.clone(),
                component: Some(component),
            }),
            Target::Meta {
                name,
                component: None,
            } => Some(Target::Meta {
                name: name.clone(),
                component: Some(component),
            }),
            Target::Control { .. }
            | Target::Meta { .. }
            | Target::Command { .. }
            | Target::Cue { .. }
            | Target::FavSlot { .. }
            | Target::Preset { .. }
            | Target::Macro { .. }
            | Target::Deck
            | Target::DeckMode
            | Target::Window { .. }
            | Target::Action(_) => None,
        };
        let (x, y) = (part(0)?, part(1)?);
        let flat = flatten(&x, &self.macros).ok()?;
        let found = locate_control(&flat, banks.scene.as_deref(), banks.meta.as_deref()).ok()?;
        let bank = match found.bank {
            BankId::Scene => banks.scene.as_deref(),
            BankId::Meta => banks.meta.as_deref(),
        }?;
        let ControlKind::Xy(_) = bank.defs().get(found.index)?.kind else {
            return None;
        };
        let on = |axis| Source::PadAxis {
            device: device.clone(),
            axis,
        };
        Some([(on(across), x), (on(up), y)])
    }

    /// Adds the mappings of `stick` that are not there yet, and returns the
    /// index of the last of the two.
    fn bind_stick(&mut self, stick: WholeStick) -> usize {
        let mut at = 0;
        for (source, target) in stick {
            let there = self
                .mappings
                .iter()
                .position(|m| m.enabled && m.source.overlaps(&source) && m.target == target);
            at = there.unwrap_or_else(|| self.bind(Armed::New(target), source));
        }
        at
    }

    fn capture(&mut self, source: &Source, signal: Signal, banks: &Banks<'_>) -> Outcome {
        let learnable = match signal {
            Signal::Analog(_) | Signal::Button(true) | Signal::Struck(_) | Signal::Delta(_) => true,
            Signal::Button(false) => false,
            // A deliberate push, not a thumb resting on the stick.
            Signal::Push(push) => push.abs() >= LEARN_PUSH,
        };
        let Some(armed) = self.learn.clone() else {
            return Outcome::Ignored;
        };
        if !learnable {
            return Outcome::Ignored;
        }
        self.learn = None;
        if matches!(&armed, Armed::Relearn(i) if *i >= self.mappings.len()) {
            // The row was deleted while learn waited: there is nothing to
            // rebind, and "learned" would name a mapping that is not there.
            return Outcome::Ignored;
        }
        if let Some(stick) = self.whole_stick(&armed, source, banks) {
            let taken = stick.iter().find_map(|(source, target)| {
                self.mappings
                    .iter()
                    .position(|m| m.enabled && m.source.overlaps(source) && m.target != *target)
                    .map(|existing| (source.clone(), existing))
            });
            if let Some((source, existing)) = taken {
                self.conflict = Some(Conflict {
                    source,
                    existing,
                    armed,
                    stick: Some(Box::new(stick)),
                });
                return Outcome::Conflict;
            }
            return Outcome::Learned(self.bind_stick(stick));
        }
        let except = match &armed {
            Armed::Relearn(i) => Some(*i),
            Armed::New(_) => None,
        };
        if let Some(existing) = find_conflict(&self.mappings, source, except) {
            let same = match &armed {
                Armed::New(target) => self.mappings.get(existing).is_some_and(|m| {
                    m.target == *target && (m.source == *source || m.has_second(source))
                }),
                Armed::Relearn(_) => false,
            };
            if same {
                return Outcome::Learned(existing);
            }
            self.conflict = Some(Conflict {
                source: source.clone(),
                existing,
                armed,
                stick: None,
            });
            return Outcome::Conflict;
        }
        Outcome::Learned(self.bind(armed, source.clone()))
    }

    /// The mappings that are endless encoders, as the hub needs to know
    /// them: device, channel, controller and encoding (D942).
    fn encoders(&self) -> impl Iterator<Item = (&Option<String>, u8, u8, crate::mapping::Encoder)> {
        self.mappings
            .iter()
            .filter(|m| m.enabled && m.encoder.is_relative())
            .filter_map(|m| match &m.source {
                Source::MidiCc {
                    device,
                    channel,
                    controller,
                } => Some((device, *channel, *controller, m.encoder)),
                Source::MidiNote { .. }
                | Source::MidiPitchBend { .. }
                | Source::MidiPressure { .. }
                | Source::MidiKeyPressure { .. }
                | Source::MidiProgram { .. }
                | Source::Osc { .. }
                | Source::PadAxis { .. }
                | Source::PadButton { .. } => None,
            })
    }

    /// The controllers mapped as endless encoders, for
    /// [`crate::Hub::set_relative`]: the hub sums their clicks (D942).
    pub fn relative_sources(&self) -> Vec<crate::hub::RelativeCc> {
        self.encoders()
            .map(
                |(device, channel, controller, encoder)| crate::hub::RelativeCc {
                    device: device.clone(),
                    channel,
                    controller,
                    encoder,
                },
            )
            .collect()
    }

    /// Whether `current` already is [`Self::relative_sources`], found
    /// without building it (the app asks every frame).
    pub fn relative_in_sync(&self, current: &[crate::hub::RelativeCc]) -> bool {
        let mut left = current.iter();
        for (device, channel, controller, encoder) in self.encoders() {
            let Some(entry) = left.next() else {
                return false;
            };
            if entry.device != *device
                || entry.channel != channel
                || entry.controller != controller
                || entry.encoder != encoder
            {
                return false;
            }
        }
        left.next().is_none()
    }

    // ------------------------------------------------------------ marks

    /// The sources that drive each control of `bank`, for the mark on its
    /// row (D563): one list per control, in mapping order, without repeats.
    /// A mapping to a macro counts for the control the macro stands for. A
    /// switched-off mapping counts for nothing, nor does one whose target is
    /// not in this bank, or that could not drive it (an XY pad or a colour
    /// named without its component).
    pub fn sources_by_control(&self, which: BankId, bank: &ControlBank) -> Vec<Vec<Source>> {
        let mut out = vec![Vec::new(); bank.defs().len()];
        let (scene, meta) = match which {
            BankId::Scene => (Some(bank), None),
            BankId::Meta => (None, Some(bank)),
        };
        for mapping in self.mappings.iter().filter(|mapping| mapping.enabled) {
            let Ok(flat) = flatten(&mapping.target, &self.macros) else {
                continue;
            };
            let Ok(found) = locate_control(&flat, scene, meta) else {
                continue;
            };
            if found.bank != which {
                continue;
            }
            if let Some(sources) = out.get_mut(found.index)
                && !sources.contains(&mapping.source)
            {
                sources.push(mapping.source.clone());
            }
        }
        out
    }

    // ------------------------------------------------------------ mapping

    /// `device` went away: its faders may be moved before
    /// they are heard again, so each has to pick its control up anew. A
    /// fader that was driving at 0.1 and comes back at 0.9 would otherwise
    /// drag the control there at its first reading.
    pub fn device_lost(&mut self, device: &str) {
        for mapping in &mut self.mappings {
            let theirs = match &mapping.source {
                Source::MidiCc { device: named, .. }
                | Source::MidiPitchBend { device: named, .. }
                | Source::MidiPressure { device: named, .. }
                | Source::MidiKeyPressure { device: named, .. }
                | Source::MidiNote { device: named, .. } => {
                    named.as_deref().is_none_or(|named| named == device)
                }
                Source::MidiProgram { .. }
                | Source::Osc { .. }
                | Source::PadAxis { .. }
                | Source::PadButton { .. } => false,
            };
            if theirs {
                mapping.runtime.pickup.reset();
            }
        }
    }

    /// The game controller `device` went away or was switched off. Its worker
    /// lets go of what it held; this is the same for what learn or a full
    /// queue kept from being heard (D1323).
    pub fn pad_lost(&mut self, device: &str) {
        for mapping in &mut self.mappings {
            if mapping.source.is_pad() && mapping.source.device().is_none_or(|d| d == device) {
                mapping.runtime = Runtime::default();
            }
        }
    }

    /// Once per frame, after its messages: every stick or trigger held over
    /// moves its control on by `dt` seconds of its push (D1322). Costs a
    /// comparison per mapping while nothing is pushed, and never allocates
    /// while something is.
    pub fn tick(&mut self, dt: f32, banks: &mut Banks<'_>, out: &mut Vec<Output>) {
        if self.learn.is_some() || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        for mapping in &mut self.mappings {
            if mapping.runtime.push == 0.0 {
                continue;
            }
            if !mapping.enabled {
                // Nothing hears it let go while it is off.
                mapping.runtime.push = 0.0;
                continue;
            }
            let cfg = mapping.cfg();
            if !cfg.rate {
                continue;
            }
            let push = mapping.runtime.push;
            let by = cfg.curve.apply(push.abs()).copysign(push) * cfg.speed * dt;
            let there = flatten(&mapping.target, &self.macros)
                .is_ok_and(|flat| carry(&cfg, &flat, by, banks, &mut self.faders, out));
            if !there {
                // Its control is not in what is playing: it starts again
                // from the stick's next move, not by surprise when a scene
                // that has it comes on.
                mapping.runtime.push = 0.0;
            }
        }
    }

    /// Macro `id`'s own key went down or up (D228): drives the macro as a
    /// momentary button mapping would, the top of its reach while held and
    /// the bottom when let go, through its glide if it has one. A toggle
    /// follows the key and a bang fires on the press.
    pub fn macro_key(
        &mut self,
        id: u32,
        down: bool,
        banks: &mut Banks<'_>,
        out: &mut Vec<Output>,
    ) -> Outcome {
        let target = Target::Macro { id };
        let flat = match flatten(&target, &self.macros) {
            Ok(flat) => flat,
            Err(resolution) => return Outcome::Unavailable(resolution.reason),
        };
        let at = match self.keys.iter().position(|(key, _)| *key == id) {
            Some(at) => at,
            None => {
                self.keys.push((id, Runtime::default()));
                self.keys.len() - 1
            }
        };
        let Some((_, runtime)) = self.keys.get_mut(at) else {
            return Outcome::Unmapped;
        };
        let cfg = Cfg {
            takeover: Takeover::Jump,
            button: ButtonMode::Momentary,
            ..Cfg::default()
        };
        match drive(
            &cfg,
            runtime,
            &flat,
            Signal::Button(down),
            banks,
            &mut self.faders,
            out,
        ) {
            Drive::Applied => Outcome::Applied(1),
            Drive::Waiting | Drive::Idle => Outcome::Applied(0),
            Drive::Unavailable(why) => Outcome::Unavailable(why),
        }
    }

    /// A message carrying two or three numbers to a whole xy pad or colour
    /// on a built-in address (`/controls/scene/pad 0.2 0.7`, the way
    /// Synesthesia and TouchOSC send them), as one source and signal per
    /// component; `None` for anything else, which [`Source::of`] reads as
    /// one signal from the first argument.
    ///
    /// Only the built-in meaning is split: an address a mapping answers to,
    /// or any message while learning, stays one event, so a mapping or a
    /// learn sees the address as it was sent.
    pub fn components(&self, message: &OscMessage) -> Option<Vec<(Source, Signal)>> {
        const WORDS: [[&str; 3]; 2] = [["x", "y", "z"], ["r", "g", "b"]];
        if !self.builtin_osc || self.learn.is_some() || !(2..=3).contains(&message.args.len()) {
            return None;
        }
        let whole = Source::Osc {
            address: message.address.clone(),
        };
        if self
            .mappings
            .iter()
            .any(|m| m.enabled && m.source.matches(&whole))
        {
            return None;
        }
        let (Target::Control {
            component: None, ..
        }
        | Target::Meta {
            component: None, ..
        }) = osc::builtin_target(&message.address, &self.macros)?
        else {
            return None;
        };
        let words = if message.args.len() == 3 {
            WORDS[1]
        } else {
            WORDS[0]
        };
        message
            .args
            .iter()
            .zip(words)
            .map(|(arg, word)| {
                let value = match *arg {
                    Arg::Float(x) => x,
                    Arg::Int(x) => x as f32,
                    Arg::Bool(_) | Arg::Impulse => return None,
                };
                Some((
                    Source::Osc {
                        address: format!("{}/{word}", message.address),
                    },
                    Signal::Analog(value.clamp(0.0, 1.0)),
                ))
            })
            .collect()
    }

    /// Handles one message. Control writes go straight to `banks`;
    /// everything else is appended to `out`.
    pub fn handle(
        &mut self,
        source: &Source,
        signal: Signal,
        banks: &mut Banks<'_>,
        out: &mut Vec<Output>,
    ) -> Outcome {
        if self.learn.is_some() {
            return self.capture(source, signal, banks);
        }
        let mut matched = false;
        let mut applied = 0_usize;
        let mut waiting = false;
        let mut unavailable: Option<String> = None;
        for mapping in &mut self.mappings {
            if !mapping.enabled {
                continue;
            }
            let Some(signal) = mapping.incoming(source, signal) else {
                continue;
            };
            matched = true;
            let cfg = mapping.cfg();
            let result = match flatten(&mapping.target, &self.macros) {
                Ok(flat) => drive(
                    &cfg,
                    &mut mapping.runtime,
                    &flat,
                    signal,
                    banks,
                    &mut self.faders,
                    out,
                ),
                Err(resolution) => Drive::Unavailable(resolution.reason),
            };
            match result {
                Drive::Applied => applied += 1,
                Drive::Waiting => waiting = true,
                Drive::Idle => {}
                Drive::Unavailable(why) => {
                    // The fader's readings are not seen while its control is
                    // away, so the last one must not count towards a
                    // crossing when the control comes back.
                    mapping.runtime.pickup.reset();
                    // Whether it is held is still followed: a CC button let
                    // go while another scene played would otherwise be down
                    // for ever, and its next press no press (D1160).
                    mapping.runtime.edge(signal, cfg.threshold);
                    unavailable = Some(why);
                }
            }
        }
        if !matched
            && self.builtin_osc
            && let Source::Osc { address } = source
            && let Some(target) = osc::builtin_target(address, &self.macros)
        {
            let result = match flatten(&target, &self.macros) {
                Ok(flat) => drive(
                    &Cfg {
                        takeover: Takeover::Jump,
                        button: ButtonMode::Momentary,
                        stateless: true,
                        ..Cfg::default()
                    },
                    &mut Runtime::default(),
                    &flat,
                    signal,
                    banks,
                    &mut self.faders,
                    out,
                ),
                Err(resolution) => Drive::Unavailable(resolution.reason),
            };
            return match result {
                Drive::Applied => Outcome::Applied(1),
                Drive::Waiting | Drive::Idle => Outcome::Applied(0),
                Drive::Unavailable(why) => Outcome::Unavailable(why),
            };
        }
        if !matched {
            Outcome::Unmapped
        } else if applied > 0 {
            Outcome::Applied(applied)
        } else if waiting {
            Outcome::Waiting
        } else if let Some(why) = unavailable {
            Outcome::Unavailable(why)
        } else {
            Outcome::Applied(0)
        }
    }
}

/// How far a stick or trigger must be pushed for learn to take it.
const LEARN_PUSH: f32 = 0.5;

/// Whether a mapping learned from `source` follows at once: an OSC sender is
/// absolute and has no way to be picked up, and a stick or trigger always
/// starts from its rest, so there is no position it was left at to wait for.
fn jumps(source: &Source) -> bool {
    source.is_osc() || source.pad_axis().is_some()
}

/// Moves what `flat` names by `by` of its reach, if it has a position; a
/// button-like target was driven by the push itself. `false` when it is not
/// in what is playing.
fn carry(
    cfg: &Cfg,
    flat: &Flat<'_>,
    by: f32,
    banks: &mut Banks<'_>,
    faders: &mut Faders,
    out: &mut Vec<Output>,
) -> bool {
    match flat.target {
        Target::Control { .. } | Target::Meta { .. } => {
            let Ok(found) = locate_control(flat, banks.scene.as_deref(), banks.meta.as_deref())
            else {
                return false;
            };
            let bank = match found.bank {
                BankId::Scene => banks.scene.as_deref_mut(),
                BankId::Meta => banks.meta.as_deref_mut(),
            };
            let Some(bank) = bank else {
                return false;
            };
            let positioned = bank.defs().get(found.index).is_some_and(|def| {
                matches!(
                    def.kind,
                    ControlKind::Slider(_)
                        | ControlKind::Knob(_)
                        | ControlKind::Xy(_)
                        | ControlKind::Color { .. }
                )
            });
            if positioned {
                nudge(cfg, *flat, bank, found, by);
            }
            true
        }
        Target::Deck => {
            let Some(current) = faders.deck else {
                return false;
            };
            let mix = moved(cfg, flat.range, current, by);
            if mix != current {
                faders.deck = Some(mix);
                out.push(deck_mix(mix));
            }
            true
        }
        Target::Window { edge } => {
            let place = faders.window_mut(*edge);
            let Some(current) = *place else {
                return false;
            };
            let to = moved(cfg, flat.range, current, by);
            if to != current {
                *place = Some(to);
                out.push(window_edge(*edge, to));
            }
            true
        }
        Target::Command { .. }
        | Target::Cue { .. }
        | Target::FavSlot { .. }
        | Target::Preset { .. }
        | Target::Macro { .. }
        | Target::DeckMode
        | Target::Action(_) => true,
    }
}

fn window_edge(edge: WindowEdge, place: f32) -> Output {
    Output::Window(edge, (place * f32::from(u16::MAX)).round() as u16)
}

fn deck_mix(shaped: f32) -> Output {
    Output::DeckMix((shaped * f32::from(u16::MAX)).round() as u16)
}

/// What driving one target did.
#[derive(Debug)]
enum Drive {
    Applied,
    Waiting,
    Idle,
    Unavailable(String),
}

fn drive(
    cfg: &Cfg,
    runtime: &mut Runtime,
    flat: &Flat<'_>,
    signal: Signal,
    banks: &mut Banks<'_>,
    faders: &mut Faders,
    out: &mut Vec<Output>,
) -> Drive {
    match flat.target {
        Target::Control { .. } | Target::Meta { .. } => {
            let found = locate_control(flat, banks.scene.as_deref(), banks.meta.as_deref());
            let found = match found {
                Ok(found) => found,
                Err(resolution) => return Drive::Unavailable(resolution.reason),
            };
            let bank = match found.bank {
                BankId::Scene => banks.scene.as_deref_mut(),
                BankId::Meta => banks.meta.as_deref_mut(),
            };
            match bank {
                Some(bank) => drive_control(cfg, runtime, *flat, signal, bank, found),
                None => Drive::Unavailable("the bank went away".to_string()),
            }
        }
        Target::Command { id } => fire(cfg, runtime, signal, out, || Output::Command(id.clone())),
        // Both count from 1, and the app takes one off: a zero would reach
        // the first.
        Target::Cue { number: 0 } => Drive::Unavailable("cue numbers start at 1".to_string()),
        Target::FavSlot { slot: 0 } => Drive::Unavailable("fav slots start at 1".to_string()),
        Target::Cue { number } => fire(cfg, runtime, signal, out, || Output::Cue(*number)),
        Target::FavSlot { slot } => fire(cfg, runtime, signal, out, || Output::FavSlot(*slot)),
        Target::Preset { name } => fire(cfg, runtime, signal, out, || Output::Preset(name.clone())),
        Target::Macro { .. } => Drive::Unavailable("a macro cannot point at a macro".to_string()),
        Target::Deck => drive_deck(cfg, runtime, flat.range, signal, &mut faders.deck, out),
        Target::DeckMode => drive_deck_mode(cfg, runtime, flat.range, signal, out),
        Target::Window { edge } => {
            let place = faders.window_mut(*edge);
            drive_window(cfg, runtime, flat.range, signal, (*edge, place), out)
        }
        Target::Action(action) => {
            fire(cfg, runtime, signal, out, || Output::Action(action.clone()))
        }
    }
}

/// The deck fader's position as a fraction of `u16::MAX`: an analog or struck
/// signal is the position (shaped by the mapping's range and curve), a button
/// is an end; an encoder's step has no position to move from and is left
/// alone. A fader with pickup waits until it reaches where the deck is, when
/// the app has said where that is (D1191); a key or a button is an end asked
/// for, and goes there.
fn drive_deck(
    cfg: &Cfg,
    runtime: &mut Runtime,
    range: Option<[f32; 2]>,
    signal: Signal,
    deck: &mut Option<f32>,
    out: &mut Vec<Output>,
) -> Drive {
    let (position, continuous) = match signal {
        Signal::Analog(value) => (value, true),
        Signal::Struck(value) => (value, false),
        Signal::Button(down) => (if down { 1.0 } else { 0.0 }, false),
        Signal::Delta(_) => return Drive::Idle,
        Signal::Push(push) => match travel(cfg, runtime, push) {
            Ok(travel) => (travel, true),
            Err(done) => return done,
        },
    };
    let shaped = cfg.shape(position, range).clamp(0.0, 1.0);
    if continuous
        && cfg.takeover == Takeover::Pickup
        && let Some(current) = *deck
        && runtime
            .pickup
            .filter(cfg.takeover, shaped, current.clamp(0.0, 1.0))
            .is_none()
    {
        return Drive::Waiting;
    }
    // The app carries the position out after the frame's messages; the ones
    // still to come in this frame are measured against it.
    if deck.is_some() {
        *deck = Some(shaped);
    }
    out.push(deck_mix(shaped));
    Drive::Applied
}

/// Where a push puts a control that has a position, for a mapping that
/// follows the stick or trigger. `Err` is what the push did when there is no
/// position to set: it has not moved, or it moves the control instead, which
/// [`Engine::tick`] does.
fn travel(cfg: &Cfg, runtime: &Runtime, push: f32) -> Result<f32, Drive> {
    if !runtime.pushed {
        // A trembling thumb inside the dead zone must not hold the control
        // where the stick rests, against the mouse or a preset.
        return Err(Drive::Idle);
    }
    if cfg.rate {
        return Err(if push == 0.0 {
            Drive::Idle
        } else {
            Drive::Applied
        });
    }
    Ok(if cfg.centred {
        (push + 1.0) / 2.0
    } else {
        push
    })
}

/// How far a push presses something that is only on or off: a stick one way,
/// the other way when the mapping is inverted; a trigger as far as it is
/// pulled.
fn press(cfg: &Cfg, push: f32) -> f32 {
    if cfg.centred && cfg.invert {
        -push
    } else {
        push
    }
}

/// The deck's blend mode, by the rule a dropdown control has: a fader is a
/// position along the choices, a press the next one, an encoder's click one
/// either way, and a stick's push one the way it goes (D1327).
fn drive_deck_mode(
    cfg: &Cfg,
    runtime: &mut Runtime,
    range: Option<[f32; 2]>,
    signal: Signal,
    out: &mut Vec<Output>,
) -> Drive {
    let pick = match signal {
        Signal::Analog(value) => {
            let shaped = cfg.shape(value, range).clamp(0.0, 1.0);
            Pick::At((shaped * f32::from(u16::MAX)).round() as u16)
        }
        Signal::Delta(clicks) => match clicks.round() as i32 {
            0 => return Drive::Idle,
            by => Pick::Step(by),
        },
        Signal::Push(push) if cfg.rate => {
            let edge = runtime.edge(Signal::Push(push.abs()), cfg.threshold);
            if !edge.pressed {
                return Drive::Idle;
            }
            Pick::Step(if (push > 0.0) != cfg.invert { 1 } else { -1 })
        }
        Signal::Push(push) => match travel(cfg, runtime, push) {
            Ok(travel) => {
                let shaped = cfg.shape(travel, range).clamp(0.0, 1.0);
                Pick::At((shaped * f32::from(u16::MAX)).round() as u16)
            }
            Err(done) => return done,
        },
        Signal::Button(_) | Signal::Struck(_) => {
            // A key struck with a velocity is a press, as for a dropdown.
            let press = match signal {
                Signal::Struck(_) => Signal::Button(true),
                Signal::Analog(_) | Signal::Button(_) | Signal::Delta(_) | Signal::Push(_) => {
                    signal
                }
            };
            if !runtime.edge(press, cfg.threshold).pressed {
                return Drive::Idle;
            }
            Pick::Step(1)
        }
    };
    out.push(Output::DeckMode(pick));
    Drive::Applied
}

/// An edge of the frequency window, `0..=1` between its lowest and highest
/// frequency: a fader or a button as for the deck, except that a fader with
/// pickup meets an edge outside its reach at the nearest end of the reach
/// (D373), and an encoder's clicks move it from where it is.
fn drive_window(
    cfg: &Cfg,
    runtime: &mut Runtime,
    range: Option<[f32; 2]>,
    signal: Signal,
    (edge, place): (WindowEdge, &mut Option<f32>),
    out: &mut Vec<Output>,
) -> Drive {
    let (a, b) = (cfg.shape(0.0, range), cfg.shape(1.0, range));
    let (low, high) = (a.min(b).clamp(0.0, 1.0), a.max(b).clamp(0.0, 1.0));
    let pick_up = cfg.takeover == Takeover::Pickup;
    let signal = match signal {
        Signal::Push(push) => match travel(cfg, runtime, push) {
            Ok(travel) => Signal::Analog(travel),
            Err(done) => return done,
        },
        Signal::Analog(_) | Signal::Struck(_) | Signal::Button(_) | Signal::Delta(_) => signal,
    };
    let position = match signal {
        Signal::Push(_) => return Drive::Idle,
        Signal::Analog(value) => {
            let wanted = cfg.shape(value, range).clamp(0.0, 1.0);
            if pick_up
                && let Some(current) = *place
                && runtime
                    .pickup
                    .filter(cfg.takeover, wanted, current.clamp(low, high))
                    .is_none()
            {
                return Drive::Waiting;
            }
            wanted
        }
        Signal::Struck(value) => cfg.shape(value, range).clamp(0.0, 1.0),
        Signal::Button(down) => cfg
            .shape(if down { 1.0 } else { 0.0 }, range)
            .clamp(0.0, 1.0),
        Signal::Delta(clicks) => {
            let Some(current) = *place else {
                return Drive::Idle;
            };
            let direction = if cfg.invert { -1.0 } else { 1.0 };
            (current + direction * clicks * cfg.step).clamp(low, high)
        }
    };
    if place.is_some() {
        *place = Some(position);
    }
    out.push(window_edge(edge, position));
    Drive::Applied
}

fn fire(
    cfg: &Cfg,
    runtime: &mut Runtime,
    signal: Signal,
    out: &mut Vec<Output>,
    make: impl FnOnce() -> Output,
) -> Drive {
    let signal = match signal {
        Signal::Push(push) => Signal::Push(press(cfg, push)),
        Signal::Analog(_) | Signal::Button(_) | Signal::Struck(_) | Signal::Delta(_) => signal,
    };
    if runtime.edge(signal, cfg.threshold).pressed {
        out.push(make());
        Drive::Applied
    } else {
        Drive::Idle
    }
}

fn drive_control(
    cfg: &Cfg,
    runtime: &mut Runtime,
    flat: Flat<'_>,
    signal: Signal,
    bank: &mut ControlBank,
    found: ControlRef,
) -> Drive {
    let outer = flat.range;
    let index = found.index;
    let Some(def) = bank.defs().get(index) else {
        return Drive::Idle;
    };
    let kind = def.kind;
    let options = def.values.len().max(1);
    // A key struck with a velocity is a press to anything not in velocity
    // mode (the mapping already turned it into a position if it was).
    let signal = match signal {
        Signal::Struck(_) => Signal::Button(true),
        Signal::Analog(_) | Signal::Button(_) | Signal::Delta(_) | Signal::Push(_) => signal,
    };
    let edge = match signal {
        // Either way steps a dropdown; one way presses a button.
        Signal::Push(push) if matches!(kind, ControlKind::Dropdown { .. }) => {
            runtime.edge(Signal::Push(push.abs()), cfg.threshold)
        }
        Signal::Push(push) => runtime.edge(Signal::Push(press(cfg, push)), cfg.threshold),
        Signal::Analog(_) | Signal::Button(_) | Signal::Struck(_) | Signal::Delta(_) => {
            runtime.edge(signal, cfg.threshold)
        }
    };
    match kind {
        ControlKind::Bang(_) => {
            if edge.pressed {
                bank.press(index);
                Drive::Applied
            } else {
                Drive::Idle
            }
        }
        ControlKind::Toggle { .. } => {
            if matches!(
                signal,
                Signal::Button(_) | Signal::Delta(_) | Signal::Push(_)
            ) && cfg.button == ButtonMode::Toggle
            {
                if edge.pressed {
                    bank.press(index);
                    return Drive::Applied;
                }
                return Drive::Idle;
            }
            if edge.pressed || edge.released || cfg.stateless {
                // An inverted stick has already chosen its way by inverting.
                let cfg = Cfg {
                    invert: cfg.invert && !cfg.centred,
                    ..*cfg
                };
                let value = cfg.shape(if edge.down { 1.0 } else { 0.0 }, outer);
                bank.set_normalized(index, Some(0), &[value]);
                Drive::Applied
            } else {
                Drive::Idle
            }
        }
        ControlKind::Dropdown { .. } => match signal {
            // Each click moves to the next option or the one before.
            Signal::Delta(clicks) => step_option(bank, index, options, clicks.round() as i64),
            Signal::Push(push) if cfg.rate => {
                if !edge.pressed {
                    return Drive::Idle;
                }
                let forward = (push > 0.0) != cfg.invert;
                step_option(bank, index, options, if forward { 1 } else { -1 })
            }
            Signal::Push(push) => match travel(cfg, runtime, push) {
                Ok(travel) => {
                    bank.set_normalized(index, Some(0), &[cfg.shape(travel, outer)]);
                    Drive::Applied
                }
                Err(done) => done,
            },
            Signal::Analog(x) => {
                let value = cfg.shape(x, outer);
                bank.set_normalized(index, Some(0), &[value]);
                Drive::Applied
            }
            Signal::Button(_) | Signal::Struck(_) => {
                if !edge.pressed {
                    return Drive::Idle;
                }
                let current = bank
                    .target(index)
                    .map_or(0, |target| target[0].round().max(0.0) as usize);
                let next = (current + 1) % options;
                bank.set(index, Some(0), &[next as f32]);
                Drive::Applied
            }
        },
        ControlKind::Slider(_)
        | ControlKind::Knob(_)
        | ControlKind::Xy(_)
        | ControlKind::Color { .. } => {
            if let Signal::Delta(clicks) = signal {
                return nudge(cfg, flat, bank, found, clicks * cfg.step);
            }
            let (travel, continuous) = match signal {
                Signal::Analog(x) => (x, true),
                Signal::Push(push) => match travel(cfg, runtime, push) {
                    Ok(travel) => (travel, true),
                    Err(done) => return done,
                },
                Signal::Delta(_) | Signal::Struck(_) => return Drive::Idle,
                Signal::Button(_) => {
                    if cfg.button == ButtonMode::Toggle {
                        if !edge.pressed {
                            return Drive::Idle;
                        }
                        // By where the control is, not by what this button
                        // did last: a preset, a fader or another scene may
                        // have moved it, and a press that "flips" to where
                        // it already is does nothing (D1160).
                        let at = position(bank, found);
                        let (low, high) = (cfg.shape(0.0, outer), cfg.shape(1.0, outer));
                        let on =
                            (at - high).abs() <= TOLERANCE && (at - high).abs() < (at - low).abs();
                        (if on { 0.0 } else { 1.0 }, false)
                    } else if edge.pressed || edge.released {
                        (if edge.down { 1.0 } else { 0.0 }, false)
                    } else {
                        return Drive::Idle;
                    }
                }
            };
            let wanted = cfg.shape(travel, outer);
            let value = if continuous && cfg.takeover == Takeover::Pickup {
                let current = position(bank, found);
                // A control outside what this mapping can reach (its range,
                // a macro's) is met at the nearest end of the reach; it
                // could never be met at all otherwise (D373).
                let (low, high) = {
                    let (a, b) = (cfg.shape(0.0, outer), cfg.shape(1.0, outer));
                    if a <= b { (a, b) } else { (b, a) }
                };
                let current = current.clamp(low, high);
                match runtime.pickup.filter(cfg.takeover, wanted, current) {
                    Some(value) => value,
                    None => return Drive::Waiting,
                }
            } else {
                wanted
            };
            match flat.glide {
                Some(seconds) => {
                    bank.set_normalized_gliding(index, found.component, &[value], seconds);
                }
                None => bank.set_normalized(index, found.component, &[value]),
            }
            Drive::Applied
        }
    }
}

/// Moves a dropdown `by` options on, round the end.
fn step_option(bank: &mut ControlBank, index: usize, options: usize, by: i64) -> Drive {
    let current = bank
        .target(index)
        .map_or(0, |target| target[0].round().max(0.0) as i64);
    let next = (current + by).rem_euclid(options as i64);
    bank.set(index, Some(0), &[next as f32]);
    Drive::Applied
}

/// Where the driven part of a control is, `0..=1` of its range.
fn position(bank: &ControlBank, found: ControlRef) -> f32 {
    let component = found.component.unwrap_or(0);
    bank.defs()
        .get(found.index)
        .zip(bank.target(found.index))
        .map_or(0.0, |(def, target)| {
            def.normalize(component, target.get(component).copied().unwrap_or(0.0))
        })
}

/// `current` moved `by` of the whole range: towards the other end when the
/// mapping is inverted, and never out of the part of the range the mapping
/// can reach.
fn moved(cfg: &Cfg, outer: Option<[f32; 2]>, current: f32, by: f32) -> f32 {
    let (a, b) = (cfg.shape(0.0, outer), cfg.shape(1.0, outer));
    let (low, high) = if a <= b { (a, b) } else { (b, a) };
    let direction = if cfg.invert { -1.0 } else { 1.0 };
    (current + direction * by).clamp(low, high)
}

/// Moves a continuous control by `by`, an encoder's clicks (D942) or a
/// frame's worth of a stick's push (D1322), as [`moved`] says. The control's own position is the start, so there is nothing to
/// pick up.
fn nudge(cfg: &Cfg, flat: Flat<'_>, bank: &mut ControlBank, found: ControlRef, by: f32) -> Drive {
    let component = found.component.unwrap_or(0);
    let Some(current) = bank
        .defs()
        .get(found.index)
        .zip(bank.target(found.index))
        .map(|(def, target)| {
            def.normalize(component, target.get(component).copied().unwrap_or(0.0))
        })
    else {
        return Drive::Idle;
    };
    let value = moved(cfg, flat.range, current, by);
    match flat.glide {
        Some(seconds) => {
            bank.set_normalized_gliding(found.index, found.component, &[value], seconds)
        }
        None => bank.set_normalized(found.index, found.component, &[value]),
    }
    Drive::Applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::Curve;
    use crate::macros::Macro;
    use anyhow::{Result, anyhow};
    use strobe_scene::control::ControlDef;
    use strobe_scene::json::RawControl;

    fn scene() -> Result<ControlBank> {
        let mut defs = Vec::new();
        for json in [
            r#"{ "NAME": "speed", "TYPE": "slider", "MIN": 0, "MAX": 10, "DEFAULT": 5 }"#,
            r#"{ "NAME": "glow", "TYPE": "slider smooth", "PARAMS": 0.1 }"#,
            r#"{ "NAME": "on", "TYPE": "toggle" }"#,
            r#"{ "NAME": "flash", "TYPE": "bang" }"#,
            r#"{ "NAME": "mode", "TYPE": "dropdown", "LABELS": ["a","b","c"], "VALUES": [0,1,2] }"#,
            r#"{ "NAME": "pad", "TYPE": "xy", "MIN": [0,0], "MAX": [1,10] }"#,
        ] {
            let raw: RawControl = serde_json::from_str(json)?;
            defs.push(ControlDef::from_raw(&raw)?);
        }
        Ok(ControlBank::new(defs)?)
    }

    struct Rig {
        scene: ControlBank,
        meta: ControlBank,
        engine: Engine,
        out: Vec<Output>,
    }

    impl Rig {
        fn new() -> Result<Self> {
            Ok(Self {
                scene: scene()?,
                meta: strobe_scene::meta::bank()?,
                engine: Engine::default(),
                out: Vec::new(),
            })
        }

        fn map(&mut self, controller: u8, target: Target) -> &mut Mapping {
            let source = Source::MidiCc {
                device: None,
                channel: 1,
                controller,
            };
            self.engine.mappings.push(Mapping::new(source, target));
            let last = self.engine.mappings.len() - 1;
            &mut self.engine.mappings[last]
        }

        fn cc(&mut self, controller: u8, value: u8) -> Outcome {
            self.send(
                Source::MidiCc {
                    device: Some("pad".into()),
                    channel: 1,
                    controller,
                },
                Signal::Analog(f32::from(value) / 127.0),
            )
        }

        fn note(&mut self, note: u8, down: bool) -> Outcome {
            self.send(
                Source::MidiNote {
                    device: Some("pad".into()),
                    channel: 1,
                    note,
                },
                Signal::Button(down),
            )
        }

        fn send(&mut self, source: Source, signal: Signal) -> Outcome {
            let mut banks = Banks {
                scene: Some(&mut self.scene),
                meta: Some(&mut self.meta),
            };
            self.engine
                .handle(&source, signal, &mut banks, &mut self.out)
        }

        fn osc(&mut self, address: &str, signal: Signal) -> Outcome {
            self.send(
                Source::Osc {
                    address: address.into(),
                },
                signal,
            )
        }

        fn value(&self, name: &str) -> Result<f32> {
            let i = self.scene.find(name).ok_or_else(|| anyhow!("no {name}"))?;
            Ok(self.scene.target(i).ok_or_else(|| anyhow!("target"))?[0])
        }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn a_fader_drives_a_slider_across_its_range() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(7, Target::control("speed")).takeover = Takeover::Jump;
        assert_eq!(rig.cc(7, 127), Outcome::Applied(1), "outcome");
        assert!(
            near(rig.value("speed")?, 10.0),
            "top: {}",
            rig.value("speed")?
        );
        rig.cc(7, 0);
        assert!(near(rig.value("speed")?, 0.0), "bottom");
        Ok(())
    }

    #[test]
    fn ten_clicks_of_an_encoder_in_one_frame_move_a_slider_ten_steps() -> Result<()> {
        let mut rig = Rig::new()?;
        let m = rig.map(16, Target::control("speed"));
        m.encoder = crate::mapping::Encoder::TwosComplement;
        m.step = 0.02;
        let source = Source::MidiCc {
            device: Some("knob".into()),
            channel: 1,
            controller: 16,
        };
        // As the hub hands them over: ten clicks summed into one message.
        assert_eq!(
            rig.send(source.clone(), Signal::Delta(10.0)),
            Outcome::Applied(1),
            "the summed clicks"
        );
        assert!(
            near(rig.value("speed")?, 7.0),
            "5 + ten steps of 0.02 of 10: {}",
            rig.value("speed")?
        );
        // And as ten raw messages, which the mapping decodes itself.
        let mut raw = Rig::new()?;
        let m = raw.map(16, Target::control("speed"));
        m.encoder = crate::mapping::Encoder::TwosComplement;
        m.step = 0.02;
        for _ in 0..10 {
            raw.cc(16, 1);
        }
        assert!(
            near(raw.value("speed")?, 7.0),
            "ten +1 messages: {}",
            raw.value("speed")?
        );
        raw.cc(16, 127);
        assert!(
            near(raw.value("speed")?, 6.8),
            "127 is one click back: {}",
            raw.value("speed")?
        );
        for _ in 0..100 {
            raw.cc(16, 1);
        }
        assert!(
            near(raw.value("speed")?, 10.0),
            "the end stops it: {}",
            raw.value("speed")?
        );
        Ok(())
    }

    #[test]
    fn the_three_encoder_encodings_read_their_clicks() {
        use crate::mapping::Encoder::{Absolute, BinaryOffset, SignBit, TwosComplement};
        for (encoder, value, clicks) in [
            (TwosComplement, 1, 1),
            (TwosComplement, 127, -1),
            (TwosComplement, 126, -2),
            (SignBit, 1, 1),
            (SignBit, 65, -1),
            (SignBit, 67, -3),
            (BinaryOffset, 65, 1),
            (BinaryOffset, 63, -1),
            (BinaryOffset, 64, 0),
            (Absolute, 5, 0),
        ] {
            assert_eq!(encoder.decode(value), clicks, "{encoder:?} {value}");
        }
    }

    #[test]
    fn a_fourteen_bit_pair_reads_as_one_value() -> Result<()> {
        let mut rig = Rig::new()?;
        let m = rig.map(1, Target::control("speed"));
        m.wide = true;
        m.takeover = Takeover::Jump;
        rig.cc(33, 127);
        rig.cc(1, 64);
        let want = f32::from((64_u16 << 7) | 127) / 16383.0 * 10.0;
        assert!(
            (rig.value("speed")? - want).abs() < 0.001,
            "CC1=64 with CC33=127: {} vs {want}",
            rig.value("speed")?
        );
        rig.cc(33, 0);
        assert!(
            (rig.value("speed")? - f32::from(64_u16 << 7) / 16383.0 * 10.0).abs() < 0.001,
            "a new least byte moves it a little: {}",
            rig.value("speed")?
        );
        assert_eq!(
            rig.cc(34, 5),
            Outcome::Unmapped,
            "another controller's least byte is nobody's"
        );
        Ok(())
    }

    #[test]
    fn a_note_in_velocity_mode_drives_a_slider_by_how_hard_it_was_struck() -> Result<()> {
        let mut rig = Rig::new()?;
        let source = Source::MidiNote {
            device: None,
            channel: 1,
            note: 36,
        };
        let mut mapping = Mapping::new(source, Target::control("speed"));
        mapping.velocity = true;
        mapping.takeover = Takeover::Jump;
        rig.engine.mappings.push(mapping);
        rig.send(
            Source::MidiNote {
                device: Some("pad".into()),
                channel: 1,
                note: 36,
            },
            Signal::Struck(64.0 / 127.0),
        );
        assert!(
            (rig.value("speed")? - 5.039).abs() < 0.01,
            "velocity 64: {}",
            rig.value("speed")?
        );
        rig.note(36, false);
        assert!(
            (rig.value("speed")? - 5.039).abs() < 0.01,
            "the release leaves it: {}",
            rig.value("speed")?
        );
        Ok(())
    }

    #[test]
    fn a_struck_note_presses_a_bang_and_pressure_drives_a_slider() -> Result<()> {
        let mut rig = Rig::new()?;
        let pad = Source::MidiNote {
            device: None,
            channel: 1,
            note: 40,
        };
        rig.engine
            .mappings
            .push(Mapping::new(pad, Target::command("next_scene")));
        rig.send(
            Source::MidiNote {
                device: Some("pad".into()),
                channel: 1,
                note: 40,
            },
            Signal::Struck(0.8),
        );
        assert_eq!(rig.out.len(), 1, "a hit is still a press: {:?}", rig.out);
        let pressure = Source::MidiPressure {
            device: None,
            channel: 1,
        };
        let mut mapping = Mapping::new(pressure, Target::control("speed"));
        mapping.takeover = Takeover::Jump;
        rig.engine.mappings.push(mapping);
        rig.send(
            Source::MidiPressure {
                device: Some("pad".into()),
                channel: 1,
            },
            Signal::Analog(1.0),
        );
        assert!(
            near(rig.value("speed")?, 10.0),
            "full pressure: {}",
            rig.value("speed")?
        );
        Ok(())
    }

    #[test]
    fn the_hub_is_told_which_controllers_are_encoders() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(16, Target::control("speed")).encoder = crate::mapping::Encoder::SignBit;
        rig.map(17, Target::control("glow"));
        let relative = rig.engine.relative_sources();
        assert_eq!(relative.len(), 1, "only the encoder: {relative:?}");
        assert_eq!(relative[0].controller, 16, "which one");
        Ok(())
    }

    #[test]
    fn range_curve_and_invert_shape_what_the_control_gets() -> Result<()> {
        let mut rig = Rig::new()?;
        let m = rig.map(7, Target::control("speed"));
        m.takeover = Takeover::Jump;
        m.range = [0.0, 0.5];
        m.curve = Curve::Exp;
        m.invert = true;
        rig.cc(7, 0);
        // travel 0 inverted is 1; exp(1) is 1; times the range's top (0.5) of 10.
        assert!(near(rig.value("speed")?, 5.0), "{}", rig.value("speed")?);
        rig.cc(7, 127);
        assert!(
            near(rig.value("speed")?, 0.0),
            "inverted top is the low end"
        );
        Ok(())
    }

    #[test]
    fn writes_go_through_the_bank_so_smoothing_still_eases() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(1, Target::control("glow")).takeover = Takeover::Jump;
        rig.cc(1, 127);
        let i = rig.scene.find("glow").ok_or_else(|| anyhow!("glow"))?;
        assert!(near(rig.value("glow")?, 1.0), "the target is set at once");
        rig.scene.tick(1.0 / 60.0);
        let output = rig.scene.output(i).ok_or_else(|| anyhow!("output"))?[0];
        assert!(
            output > 0.0 && output < 0.5,
            "the output eases toward it: {output}"
        );
        Ok(())
    }

    #[test]
    fn a_macro_with_a_glide_eases_even_a_plain_slider() -> Result<()> {
        let mut rig = Rig::new()?;
        let id = rig
            .engine
            .macros
            .add(Macro::new("Speed", Target::control("speed")));
        rig.engine.macros.set_glide(id, Some(0.5));
        rig.map(7, Target::Macro { id }).takeover = Takeover::Jump;
        rig.cc(7, 127);
        let i = rig.scene.find("speed").ok_or_else(|| anyhow!("speed"))?;
        assert!(near(rig.value("speed")?, 10.0), "the target is set at once");
        rig.scene.tick(0.1);
        let output = rig.scene.output(i).ok_or_else(|| anyhow!("output"))?[0];
        assert!(
            output > 5.0 && output < 6.0,
            "a plain slider glides from 5 toward 10: {output}"
        );
        rig.engine.macros.set_glide(id, Some(-1.0));
        assert_eq!(
            rig.engine.macros.get(id).and_then(|m| m.glide),
            None,
            "a non-positive glide is none"
        );
        Ok(())
    }

    #[test]
    fn a_macro_key_drives_to_the_top_of_its_reach_while_held() -> Result<()> {
        let mut rig = Rig::new()?;
        let id = rig
            .engine
            .macros
            .add(Macro::new("Speed", Target::control("speed")));
        rig.engine.macros.set_range(id, Some([0.2, 0.8]));
        let mut banks = Banks {
            scene: Some(&mut rig.scene),
            meta: Some(&mut rig.meta),
        };
        let down = rig.engine.macro_key(id, true, &mut banks, &mut rig.out);
        assert_eq!(down, Outcome::Applied(1), "the press drives it");
        assert!(near(rig.value("speed")?, 8.0), "the top of the reach");
        let mut banks = Banks {
            scene: Some(&mut rig.scene),
            meta: Some(&mut rig.meta),
        };
        rig.engine.macro_key(id, false, &mut banks, &mut rig.out);
        assert!(near(rig.value("speed")?, 2.0), "and the bottom on release");

        let other = rig
            .engine
            .macros
            .add(Macro::new("Glow", Target::control("glow")));
        rig.engine.macros.set_key(id, Some("Q".into()));
        rig.engine.macros.set_key(other, Some("q".into()));
        assert_eq!(
            rig.engine.macros.get(id).and_then(|m| m.key.clone()),
            None,
            "one key drives one macro: the second takes it"
        );
        Ok(())
    }

    #[test]
    fn pickup_ignores_the_fader_until_it_reaches_the_control() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(7, Target::control("speed"));
        // speed is at 5 of 10 (0.5). A fader at the bottom must not drag it.
        assert_eq!(rig.cc(7, 0), Outcome::Waiting, "far below");
        assert!(near(rig.value("speed")?, 5.0), "unchanged");
        assert_eq!(rig.cc(7, 30), Outcome::Waiting, "approaching");
        assert!(near(rig.value("speed")?, 5.0), "still unchanged");
        // Sweeping past 0.5 crosses it: from here the fader drives.
        assert_eq!(rig.cc(7, 100), Outcome::Applied(1), "crossed");
        assert!(
            near(rig.value("speed")?, 10.0 * 100.0 / 127.0),
            "{}",
            rig.value("speed")?
        );
        Ok(())
    }

    #[test]
    fn a_fader_meets_a_reacting_control_at_the_operators_value() -> Result<()> {
        // D1219: the reaction has the shader at the top of the range, and
        // the fader still compares itself with where the operator left it.
        use strobe_scene::control::react::{Rate, Shape, Source as From};
        use strobe_scene::control::{Reaction, Signals};
        let mut rig = Rig::new()?;
        rig.map(7, Target::control("speed"));
        let index = rig
            .scene
            .find("speed")
            .ok_or_else(|| anyhow::anyhow!("no speed"))?;
        rig.scene.set_reaction(
            index,
            Reaction {
                source: From::Lfo {
                    shape: Shape::Square,
                    rate: Rate::Hz(0.01),
                    both: false,
                },
                attack: 0.0,
                release: 0.0,
                amount: 0.5,
                axes: Default::default(),
                step: None,
            },
        );
        let quiet = Signals::SILENT;
        rig.scene.tick_with(1.0 / 60.0, 1.0, &quiet);
        let shown = rig.scene.output(index).map_or(0.0, |v| v[0]);
        assert!(near(shown, 10.0), "the shader has it at the top: {shown}");
        assert_eq!(rig.cc(7, 127), Outcome::Waiting, "not where it looks");
        assert_eq!(rig.cc(7, 60), Outcome::Applied(1), "but where it was set");
        let set = 10.0 * 60.0 / 127.0;
        assert!(near(rig.value("speed")?, set), "the fader moves the base");
        rig.scene.tick_with(1.0 / 60.0, 1.0, &quiet);
        let shown = rig.scene.output(index).map_or(0.0, |v| v[0]);
        assert!(
            near(shown, set + 5.0),
            "and the reaction goes on from it: {shown}"
        );
        rig.scene.clear_reaction(index);
        rig.scene.tick_with(1.0 / 60.0, 1.0, &quiet);
        let shown = rig.scene.output(index).map_or(0.0, |v| v[0]);
        assert_eq!(shown, rig.value("speed")?, "off, it is exactly the base");
        Ok(())
    }

    #[test]
    fn a_fader_moved_while_its_device_was_unplugged_does_not_jump_its_control() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(7, Target::control("speed"));
        assert_eq!(rig.cc(7, 0), Outcome::Waiting, "far below");
        assert_eq!(rig.cc(7, 64), Outcome::Applied(1), "crossed: it drives");
        let held = rig.value("speed")?;
        // Another device going away changes nothing.
        rig.engine.device_lost("other");
        assert_eq!(rig.cc(7, 65), Outcome::Applied(1), "still driving");
        rig.engine.device_lost("pad");
        // The cable is back, and the fader was pushed up meanwhile.
        assert_eq!(rig.cc(7, 120), Outcome::Waiting, "it must pick up again");
        assert!(
            (rig.value("speed")? - held).abs() < 0.2,
            "the control stayed at {held}: {}",
            rig.value("speed")?
        );
        assert_eq!(rig.cc(7, 60), Outcome::Applied(1), "and it can");
        Ok(())
    }

    #[test]
    fn a_fader_moved_while_its_control_was_away_does_not_jump_it_on_return() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(7, Target::control("speed"));
        // speed is at 0.5; the fader rests low, not picked up.
        assert_eq!(rig.cc(7, 25), Outcome::Waiting, "far below");
        // A scene without speed plays, and the fader is pushed up meanwhile.
        let raw: RawControl = serde_json::from_str(r#"{ "NAME": "other", "TYPE": "slider" }"#)?;
        let mut other = ControlBank::new(vec![ControlDef::from_raw(&raw)?])?;
        let source = Source::MidiCc {
            device: Some("pad".into()),
            channel: 1,
            controller: 7,
        };
        let mut banks = Banks {
            scene: Some(&mut other),
            meta: Some(&mut rig.meta),
        };
        let away = rig
            .engine
            .handle(&source, Signal::Analog(0.8), &mut banks, &mut rig.out);
        assert!(matches!(away, Outcome::Unavailable(_)), "{away:?}");
        // speed's scene is back, still at 0.5. The fader's next reading is
        // at 0.81: it never travelled through 0.5 while it was being read.
        assert_eq!(
            rig.cc(7, 103),
            Outcome::Waiting,
            "no crossing was seen, so no pickup"
        );
        assert!(
            near(rig.value("speed")?, 5.0),
            "not dragged to the fader: {}",
            rig.value("speed")?
        );
        Ok(())
    }

    #[test]
    fn a_fader_whose_range_cannot_reach_the_control_picks_it_up_at_the_nearest_end() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(7, Target::control("speed")).range = [0.0, 0.5];
        // A preset put speed at 8 of 10, beyond what this fader may reach.
        let speed = rig.scene.find("speed").ok_or_else(|| anyhow!("speed"))?;
        rig.scene.set(speed, None, &[8.0]);
        let mut outcomes = Vec::new();
        for value in [0, 32, 64, 100, 127] {
            outcomes.push(rig.cc(7, value));
        }
        assert_eq!(
            outcomes.last(),
            Some(&Outcome::Applied(1)),
            "at the top of its reach the fader has met the control: {outcomes:?}"
        );
        assert!(near(rig.value("speed")?, 5.0), "{}", rig.value("speed")?);
        rig.cc(7, 64);
        assert!(
            near(rig.value("speed")?, 10.0 * 0.5 * 64.0 / 127.0),
            "and drives it from there: {}",
            rig.value("speed")?
        );
        Ok(())
    }

    #[test]
    fn a_change_from_the_ui_makes_the_fader_pick_the_control_up_again() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(7, Target::control("speed"));
        rig.cc(7, 64);
        assert!(near(rig.value("speed")?, 5.04), "engaged at the middle");
        let speed = rig.scene.find("speed").ok_or_else(|| anyhow!("speed"))?;
        rig.scene.set(speed, None, &[1.0]);
        assert_eq!(
            rig.cc(7, 70),
            Outcome::Waiting,
            "a recalled preset moved it; the fader must catch up"
        );
        assert!(near(rig.value("speed")?, 1.0), "not dragged");
        Ok(())
    }

    #[test]
    fn a_pad_toggles_a_toggle_and_momentary_follows_the_pad() -> Result<()> {
        let mut rig = Rig::new()?;
        let source = Source::MidiNote {
            device: None,
            channel: 1,
            note: 36,
        };
        rig.engine
            .mappings
            .push(Mapping::new(source, Target::control("on")));
        rig.note(36, true);
        rig.note(36, false);
        assert!(near(rig.value("on")?, 1.0), "latched on after one press");
        rig.note(36, true);
        rig.note(36, false);
        assert!(near(rig.value("on")?, 0.0), "second press turns it off");
        rig.engine.mappings[0].button = ButtonMode::Momentary;
        rig.note(36, true);
        assert!(near(rig.value("on")?, 1.0), "on while held");
        rig.note(36, false);
        assert!(near(rig.value("on")?, 0.0), "off on release");
        Ok(())
    }

    #[test]
    fn a_pad_presses_a_bang_once_per_press() -> Result<()> {
        let mut rig = Rig::new()?;
        let source = Source::MidiNote {
            device: None,
            channel: 1,
            note: 37,
        };
        rig.engine
            .mappings
            .push(Mapping::new(source, Target::control("flash")));
        rig.note(37, true);
        rig.note(37, false);
        rig.note(37, true);
        rig.scene.tick(1.0 / 60.0);
        let i = rig.scene.find("flash").ok_or_else(|| anyhow!("flash"))?;
        let output = rig.scene.output(i).ok_or_else(|| anyhow!("out"))?[0];
        assert!(near(output, 1.0), "the bang fires for its frame: {output}");
        rig.scene.tick(1.0 / 60.0);
        let output = rig.scene.output(i).ok_or_else(|| anyhow!("out"))?[0];
        assert!(near(output, 0.0), "and only that frame");
        Ok(())
    }

    #[test]
    fn a_fader_can_drive_a_toggle_and_a_dropdown() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(1, Target::control("on"));
        rig.map(2, Target::control("mode")).takeover = Takeover::Jump;
        rig.cc(1, 127);
        assert!(near(rig.value("on")?, 1.0), "above the threshold is on");
        rig.cc(1, 0);
        assert!(near(rig.value("on")?, 0.0), "below is off");
        rig.cc(2, 127);
        assert!(near(rig.value("mode")?, 2.0), "top picks the last option");
        rig.cc(2, 64);
        assert!(near(rig.value("mode")?, 1.0), "middle picks the middle one");
        Ok(())
    }

    #[test]
    fn a_pad_steps_a_dropdown_and_wraps() -> Result<()> {
        let mut rig = Rig::new()?;
        let source = Source::MidiNote {
            device: None,
            channel: 1,
            note: 40,
        };
        rig.engine
            .mappings
            .push(Mapping::new(source, Target::control("mode")));
        for expected in [1.0, 2.0, 0.0] {
            rig.note(40, true);
            rig.note(40, false);
            assert!(near(rig.value("mode")?, expected), "steps to {expected}");
        }
        Ok(())
    }

    #[test]
    fn one_fader_drives_one_component_of_a_pad() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(
            5,
            Target::Control {
                name: "pad".into(),
                component: Some(1),
            },
        )
        .takeover = Takeover::Jump;
        rig.cc(5, 127);
        let i = rig.scene.find("pad").ok_or_else(|| anyhow!("pad"))?;
        let target = rig.scene.target(i).ok_or_else(|| anyhow!("t"))?;
        assert!(near(target[0], 0.0), "x untouched");
        assert!(near(target[1], 10.0), "y driven: {}", target[1]);
        Ok(())
    }

    #[test]
    fn a_mapping_without_a_component_on_a_pad_does_nothing_and_says_why() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(5, Target::control("pad"));
        let outcome = rig.cc(5, 100);
        let Outcome::Unavailable(why) = outcome else {
            return Err(anyhow!("expected unavailable, got {outcome:?}"));
        };
        assert!(why.contains("components"), "{why}");
        Ok(())
    }

    #[test]
    fn a_missing_control_is_unavailable_and_changes_nothing() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(7, Target::control("not_in_this_scene"));
        let outcome = rig.cc(7, 100);
        let Outcome::Unavailable(why) = outcome else {
            return Err(anyhow!("expected unavailable, got {outcome:?}"));
        };
        assert!(why.contains("not_in_this_scene"), "{why}");
        assert!(near(rig.value("speed")?, 5.0), "nothing moved");
        Ok(())
    }

    #[test]
    fn no_scene_playing_makes_scene_targets_unavailable_but_meta_still_works() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(1, Target::control("speed"));
        rig.map(2, Target::meta("hue")).takeover = Takeover::Jump;
        let mut banks = Banks {
            scene: None,
            meta: Some(&mut rig.meta),
        };
        let source = |controller| Source::MidiCc {
            device: Some("d".into()),
            channel: 1,
            controller,
        };
        let a = rig
            .engine
            .handle(&source(1), Signal::Analog(1.0), &mut banks, &mut rig.out);
        assert!(matches!(a, Outcome::Unavailable(_)), "scene target: {a:?}");
        let b = rig
            .engine
            .handle(&source(2), Signal::Analog(1.0), &mut banks, &mut rig.out);
        assert_eq!(b, Outcome::Applied(1), "meta target");
        let hue = rig.meta.find("hue").ok_or_else(|| anyhow!("hue"))?;
        assert!(
            near(rig.meta.target(hue).ok_or_else(|| anyhow!("t"))?[0], 1.0),
            "hue moved"
        );
        Ok(())
    }

    #[test]
    fn commands_fire_on_the_press_edge_only_even_from_a_shaky_fader() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(9, Target::command("next_scene"));
        for value in [10, 70, 80, 62, 66, 80, 20, 100] {
            rig.cc(9, value);
        }
        assert_eq!(
            rig.out,
            vec![
                Output::Command("next_scene".into()),
                Output::Command("next_scene".into())
            ],
            "two presses: the wobble around the line did not machine-gun"
        );
        Ok(())
    }

    #[test]
    fn a_source_with_no_release_fires_every_time_it_is_sent() -> Result<()> {
        use crate::event::{InputEvent, OscMessage};
        use crate::message::MidiMessage;
        use std::sync::Arc;
        let mut rig = Rig::new()?;
        let program = InputEvent::Midi {
            device: Arc::from("pad"),
            message: MidiMessage::ProgramChange {
                channel: 0,
                program: 5,
            },
        };
        let go = InputEvent::Osc(OscMessage {
            address: "/go".into(),
            args: Vec::new(),
        });
        for (event, id) in [(&program, "next_scene"), (&go, "toggle_blackout")] {
            let (source, _) = Source::of(event).ok_or_else(|| anyhow!("a source"))?;
            rig.engine
                .mappings
                .push(Mapping::new(source.for_any_device(), Target::command(id)));
        }
        for _ in 0..3 {
            for event in [&program, &go] {
                let (source, signal) = Source::of(event).ok_or_else(|| anyhow!("a source"))?;
                rig.send(source, signal);
            }
        }
        let fired = |id: &str| {
            rig.out
                .iter()
                .filter(|o| **o == Output::Command(id.into()))
                .count()
        };
        assert_eq!(fired("next_scene"), 3, "a program change has no release");
        assert_eq!(fired("toggle_blackout"), 3, "an OSC trigger has no release");
        Ok(())
    }

    #[test]
    fn a_press_after_a_lost_release_is_still_a_press() -> Result<()> {
        let mut rig = Rig::new()?;
        let source = Source::MidiNote {
            device: None,
            channel: 1,
            note: 36,
        };
        rig.engine
            .mappings
            .push(Mapping::new(source, Target::control("on")));
        rig.note(36, true);
        // The note off was dropped (a full queue, an unplugged cable).
        rig.note(36, true);
        rig.note(36, false);
        assert!(
            near(rig.value("on")?, 0.0),
            "the second press toggled it off again"
        );
        Ok(())
    }

    #[test]
    fn a_cc_mapped_to_the_deck_fader_sends_its_position() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(21, Target::Deck);
        rig.cc(21, 0);
        rig.cc(21, 127);
        rig.cc(21, 64);
        let half = (f32::from(64_u8) / 127.0 * f32::from(u16::MAX)).round() as u16;
        assert_eq!(
            rig.out,
            vec![
                Output::DeckMix(0),
                Output::DeckMix(u16::MAX),
                Output::DeckMix(half)
            ],
            "each message is a position, ends included"
        );
        Ok(())
    }

    #[test]
    fn a_fader_with_pickup_does_not_move_the_deck_until_it_reaches_it() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(21, Target::Deck);
        // A scene is staged and the mix is at the live end; the fader rests
        // at the top, where the last Take left it.
        rig.engine.set_faders(Faders {
            deck: Some(0.0),
            ..Faders::default()
        });
        let outcome = rig.cc(21, 126);
        assert!(
            rig.out.is_empty(),
            "a fader at the top does not put the staged scene on the output: {:?}",
            rig.out
        );
        assert!(
            matches!(outcome, Outcome::Waiting),
            "it waits for pickup: {outcome:?}"
        );
        rig.cc(21, 127);
        assert!(rig.out.is_empty(), "nor take it: {:?}", rig.out);
        // Brought down to the live end it has the deck, and several
        // messages in one frame, before the app has moved the mix, all count.
        rig.cc(21, 60);
        rig.cc(21, 0);
        rig.cc(21, 30);
        rig.cc(21, 90);
        let last = (f32::from(90_u8) / 127.0 * f32::from(u16::MAX)).round() as u16;
        assert_eq!(rig.out.len(), 3, "picked up at the bottom: {:?}", rig.out);
        assert_eq!(rig.out.last(), Some(&Output::DeckMix(last)), "and followed");
        // A Take put the mix back at 0 with the fader still up.
        rig.out.clear();
        rig.engine.set_faders(Faders {
            deck: Some(0.0),
            ..Faders::default()
        });
        rig.cc(21, 88);
        assert!(rig.out.is_empty(), "dropped again: {:?}", rig.out);
        // Jump is still a jump, and so is a button.
        rig.engine.mappings[0].takeover = Takeover::Jump;
        rig.cc(21, 127);
        assert_eq!(rig.out, vec![Output::DeckMix(u16::MAX)], "jump follows");
        Ok(())
    }

    #[test]
    fn the_deck_fader_honours_the_mappings_range_and_invert() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(22, Target::Deck).invert = true;
        rig.cc(22, 127);
        assert_eq!(rig.out, vec![Output::DeckMix(0)], "inverted, full is live");
        Ok(())
    }

    #[test]
    fn the_builtin_osc_address_drives_the_deck_fader() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.osc("/strobe/deck/mix", Signal::Analog(0.5));
        rig.osc("/strobe/deck/mix", Signal::Analog(2.0));
        assert_eq!(
            rig.out,
            vec![
                Output::DeckMix((0.5_f32 * f32::from(u16::MAX)).round() as u16),
                Output::DeckMix(u16::MAX)
            ],
            "a position, clamped to the end"
        );
        Ok(())
    }

    #[test]
    fn the_decks_blend_mode_answers_as_a_dropdown_does() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(23, Target::DeckMode);
        rig.cc(23, 0);
        rig.cc(23, 127);
        rig.engine.mappings.push(Mapping::new(
            Source::MidiNote {
                device: None,
                channel: 1,
                note: 36,
            },
            Target::DeckMode,
        ));
        rig.note(36, true);
        rig.note(36, false);
        rig.osc("/strobe/deck/mode", Signal::Analog(0.25));
        let quarter = (0.25 * f32::from(u16::MAX)).round() as u16;
        assert_eq!(
            rig.out,
            vec![
                Output::DeckMode(Pick::At(0)),
                Output::DeckMode(Pick::At(u16::MAX)),
                Output::DeckMode(Pick::Step(1)),
                Output::DeckMode(Pick::At(quarter)),
            ],
            "a fader's ends, one step for a press and its release, and the OSC address"
        );
        Ok(())
    }

    #[test]
    fn a_pick_is_a_place_along_the_list_or_a_step_around_it() {
        for (position, index) in [(0.0, 0), (0.25, 1), (0.5, 2), (0.75, 3), (1.0, 4)] {
            let at = Pick::At((position * f32::from(u16::MAX)) as u16);
            assert_eq!(at.index(3, 5), index, "{position} along five choices");
        }
        assert_eq!(Pick::Step(1).index(4, 5), 0, "past the last is the first");
        assert_eq!(
            Pick::Step(-1).index(0, 5),
            4,
            "before the first is the last"
        );
        assert_eq!(Pick::Step(1).index(0, 0), 0, "a list of none");
        assert_eq!(Pick::At(u16::MAX).index(0, 0), 0, "nor has it a last");
    }

    #[test]
    fn learn_binds_a_controller_to_the_deck_fader() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.engine.arm_new(Target::Deck);
        rig.cc(30, 100);
        assert!(
            rig.engine
                .mappings
                .iter()
                .any(|mapping| mapping.target == Target::Deck),
            "learn made a mapping for the deck"
        );
        rig.out.clear();
        rig.cc(30, 127);
        assert_eq!(rig.out, vec![Output::DeckMix(u16::MAX)], "and it drives it");
        Ok(())
    }

    #[test]
    fn a_fader_an_encoder_and_osc_move_the_frequency_windows_edges() -> Result<()> {
        let (low, high) = (WindowEdge::Low, WindowEdge::High);
        let mut rig = Rig::new()?;
        rig.map(23, Target::Window { edge: high });
        rig.engine.set_faders(Faders {
            window: [Some(0.2), Some(0.5)],
            ..Faders::default()
        });
        assert!(
            matches!(rig.cc(23, 127), Outcome::Waiting),
            "a fader waits until it reaches the edge"
        );
        assert!(rig.out.is_empty(), "nothing jumped: {:?}", rig.out);
        rig.cc(23, 0);
        assert_eq!(rig.out, vec![Output::Window(high, 0)], "then it has it");

        rig.out.clear();
        rig.osc("/strobe/window/low", Signal::Analog(1.0));
        assert_eq!(
            rig.out,
            vec![Output::Window(low, u16::MAX)],
            "OSC says a place"
        );

        rig.out.clear();
        rig.engine.set_faders(Faders {
            window: [Some(0.2), Some(0.5)],
            ..Faders::default()
        });
        rig.map(24, Target::Window { edge: low }).step = 0.1;
        rig.send(
            Source::MidiCc {
                device: None,
                channel: 1,
                controller: 24,
            },
            Signal::Delta(1.0),
        );
        let place = (0.3_f32 * f32::from(u16::MAX)).round() as u16;
        assert_eq!(
            rig.out,
            vec![Output::Window(low, place)],
            "a click is a step from where the edge is"
        );
        Ok(())
    }

    #[test]
    fn cue_fav_and_preset_targets_produce_outputs() -> Result<()> {
        let mut rig = Rig::new()?;
        for (note, target) in [
            (60, Target::Cue { number: 4 }),
            (61, Target::FavSlot { slot: 2 }),
            (
                62,
                Target::Preset {
                    name: "slow".into(),
                },
            ),
        ] {
            let source = Source::MidiNote {
                device: None,
                channel: 1,
                note,
            };
            rig.engine.mappings.push(Mapping::new(source, target));
            rig.note(note, true);
            rig.note(note, false);
        }
        assert_eq!(
            rig.out,
            vec![
                Output::Cue(4),
                Output::FavSlot(2),
                Output::Preset("slow".into())
            ],
            "outputs in order"
        );
        Ok(())
    }

    #[test]
    fn fav_slot_and_cue_zero_recall_nothing() -> Result<()> {
        let mut rig = Rig::new()?;
        // The app counts both from 1 and subtracts one, so a zero reached
        // fav slot 1 and cue 1.
        rig.osc("/strobe/fav/0", Signal::Button(true));
        for (note, target) in [
            (70, Target::FavSlot { slot: 0 }),
            (71, Target::Cue { number: 0 }),
        ] {
            let source = Source::MidiNote {
                device: None,
                channel: 1,
                note,
            };
            rig.engine.mappings.push(Mapping::new(source, target));
            let outcome = rig.note(note, true);
            assert!(
                matches!(outcome, Outcome::Unavailable(_)),
                "says why: {outcome:?}"
            );
        }
        assert!(rig.out.is_empty(), "nothing recalled: {:?}", rig.out);
        Ok(())
    }

    #[test]
    fn a_macro_target_drives_the_macros_control_within_its_range() -> Result<()> {
        let mut rig = Rig::new()?;
        let mut m = Macro::new("Speed", Target::control("speed"));
        m.range = Some([0.0, 0.5]);
        let id = rig.engine.macros.add(m);
        rig.map(7, Target::Macro { id }).takeover = Takeover::Jump;
        rig.cc(7, 127);
        assert!(
            near(rig.value("speed")?, 5.0),
            "the top of the macro's range: {}",
            rig.value("speed")?
        );
        rig.engine.macros.set_enabled(id, false);
        assert!(
            matches!(rig.cc(7, 0), Outcome::Unavailable(_)),
            "a disabled macro ignores the mapping"
        );
        Ok(())
    }

    #[test]
    fn a_disabled_mapping_is_silent() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(7, Target::control("speed")).enabled = false;
        assert_eq!(rig.cc(7, 100), Outcome::Unmapped, "off");
        Ok(())
    }

    #[test]
    fn a_device_specific_mapping_ignores_other_devices() -> Result<()> {
        let mut rig = Rig::new()?;
        let m = rig.map(7, Target::control("speed"));
        m.takeover = Takeover::Jump;
        m.source = Source::MidiCc {
            device: Some("other".into()),
            channel: 1,
            controller: 7,
        };
        assert_eq!(rig.cc(7, 100), Outcome::Unmapped, "pad is not other");
        Ok(())
    }

    #[test]
    fn unmapped_midi_is_just_unmapped() -> Result<()> {
        let mut rig = Rig::new()?;
        assert_eq!(rig.cc(99, 1), Outcome::Unmapped, "nothing");
        assert!(rig.out.is_empty(), "no outputs");
        Ok(())
    }

    // -------------------------------------------------------- built-in OSC

    #[test]
    fn synesthesia_addresses_reach_the_same_controls() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.osc("/controls/scene/speed", Signal::Analog(1.0));
        assert!(near(rig.value("speed")?, 10.0), "scene control by name");
        // The second slider is `glow`; the first is `speed`.
        rig.osc("/controls/global/slider/2", Signal::Analog(1.0));
        let glow = rig.scene.find("glow").ok_or_else(|| anyhow!("glow"))?;
        assert!(
            near(rig.scene.target(glow).ok_or_else(|| anyhow!("t"))?[0], 1.0),
            "the second slider by position"
        );
        assert!(
            matches!(
                rig.osc("/controls/global/slider/3", Signal::Analog(1.0)),
                Outcome::Unavailable(_)
            ),
            "there is no third slider"
        );
        rig.osc("/controls/global/xy/1/y", Signal::Analog(0.5));
        let pad = rig.scene.find("pad").ok_or_else(|| anyhow!("pad"))?;
        assert!(
            near(rig.scene.target(pad).ok_or_else(|| anyhow!("t"))?[1], 5.0),
            "one component of the first pad"
        );
        rig.osc("/playlist/next", Signal::Analog(1.0));
        rig.osc("/favslots/2", Signal::Analog(1.0));
        assert_eq!(
            rig.out,
            vec![Output::Command("next_scene".into()), Output::FavSlot(2)],
            "commands and fav slots"
        );
        // Default and random go out for the app to carry out (D247).
        rig.out.clear();
        rig.osc("/controls/scene/speed/random", Signal::Analog(1.0));
        assert_eq!(
            rig.out,
            vec![Output::Action(crate::ControlAction {
                verb: crate::Verb::Random,
                bank: crate::ActionBank::Scene,
                group: None,
                name: Some("speed".into()),
            })],
            "random on one control"
        );
        assert_eq!(
            rig.osc("/controls/scene/speed/lock", Signal::Analog(1.0)),
            Outcome::Unmapped,
            "a suffix Strobe has no meaning for is left alone"
        );
        Ok(())
    }

    #[test]
    fn two_numbers_to_a_whole_pad_set_both_components() -> Result<()> {
        let mut rig = Rig::new()?;
        let message = OscMessage {
            address: "/controls/scene/pad".into(),
            args: vec![Arg::Float(0.25), Arg::Float(0.5)],
        };
        let parts = rig
            .engine
            .components(&message)
            .ok_or_else(|| anyhow!("not split"))?;
        assert_eq!(parts.len(), 2, "x and y: {parts:?}");
        for (source, signal) in parts {
            rig.send(source, signal);
        }
        let pad = rig.scene.find("pad").ok_or_else(|| anyhow!("pad"))?;
        let value = rig.scene.target(pad).ok_or_else(|| anyhow!("t"))?;
        assert!(near(value[0], 0.25) && near(value[1], 5.0), "{value:?}");

        let one = OscMessage {
            args: vec![Arg::Float(0.5)],
            ..message.clone()
        };
        assert!(
            rig.engine.components(&one).is_none(),
            "one number is one signal"
        );
        let slider = OscMessage {
            address: "/controls/scene/speed/x".into(),
            ..message.clone()
        };
        assert!(
            rig.engine.components(&slider).is_none(),
            "an address with a component is not split again"
        );
        rig.engine.mappings.push(Mapping::new(
            Source::Osc {
                address: "/controls/scene/pad".into(),
            },
            Target::control("speed"),
        ));
        assert!(
            rig.engine.components(&message).is_none(),
            "a mapping on the address sees it whole"
        );
        Ok(())
    }

    #[test]
    fn the_builtin_osc_space_drives_controls_meta_and_commands_with_no_mapping() -> Result<()> {
        let mut rig = Rig::new()?;
        assert_eq!(
            rig.osc("/strobe/control/speed", Signal::Analog(0.5)),
            Outcome::Applied(1),
            "control"
        );
        assert!(near(rig.value("speed")?, 5.0), "jumped to half");
        rig.osc("/strobe/meta/hue", Signal::Analog(0.25));
        let hue = rig.meta.find("hue").ok_or_else(|| anyhow!("hue"))?;
        assert!(
            near(rig.meta.target(hue).ok_or_else(|| anyhow!("t"))?[0], 0.25),
            "meta"
        );
        rig.osc("/strobe/cmd/next_scene", Signal::Button(true));
        rig.osc("/strobe/cmd/next_scene", Signal::Analog(1.0));
        rig.osc("/strobe/cmd/next_scene", Signal::Analog(0.0));
        assert_eq!(
            rig.out,
            vec![
                Output::Command("next_scene".into()),
                Output::Command("next_scene".into())
            ],
            "a press fires; a zero does not"
        );
        Ok(())
    }

    #[test]
    fn builtin_toggles_follow_their_argument_and_bangs_press() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.osc("/strobe/control/on", Signal::Analog(1.0));
        assert!(near(rig.value("on")?, 1.0), "on");
        rig.osc("/strobe/control/on", Signal::Analog(0.0));
        assert!(near(rig.value("on")?, 0.0), "off");
        rig.osc("/strobe/control/on", Signal::Button(true));
        assert!(near(rig.value("on")?, 1.0), "true is on");
        rig.osc("/strobe/control/on", Signal::Button(false));
        assert!(near(rig.value("on")?, 0.0), "false is off");
        assert_eq!(
            rig.osc("/strobe/control/flash", Signal::Button(true)),
            Outcome::Applied(1),
            "bang"
        );
        Ok(())
    }

    #[test]
    fn a_mapping_for_an_address_beats_its_builtin_meaning_and_the_space_can_be_off() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.engine.mappings.push(Mapping::new(
            Source::Osc {
                address: "/strobe/control/speed".into(),
            },
            Target::control("glow"),
        ));
        rig.engine.mappings[0].takeover = Takeover::Jump;
        rig.osc("/strobe/control/speed", Signal::Analog(1.0));
        assert!(near(rig.value("glow")?, 1.0), "the mapping drove glow");
        assert!(near(rig.value("speed")?, 5.0), "and not speed");
        rig.engine.builtin_osc = false;
        assert_eq!(
            rig.osc("/strobe/control/speed", Signal::Analog(0.0)),
            Outcome::Applied(1),
            "mapped address still works"
        );
        assert_eq!(
            rig.osc("/strobe/meta/hue", Signal::Analog(1.0)),
            Outcome::Unmapped,
            "built-ins are off"
        );
        Ok(())
    }

    #[test]
    fn an_unknown_control_over_osc_is_unavailable() -> Result<()> {
        let mut rig = Rig::new()?;
        assert!(
            matches!(
                rig.osc("/strobe/control/nope", Signal::Analog(1.0)),
                Outcome::Unavailable(_)
            ),
            "reported, not applied"
        );
        Ok(())
    }

    // -------------------------------------------------------------- learn

    #[test]
    fn learn_binds_the_next_message_and_then_the_mapping_drives_the_target() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.engine.arm_new(Target::control("speed"));
        assert!(
            rig.engine.is_learning_target(&Target::control("speed")),
            "armed"
        );
        assert_eq!(rig.cc(21, 64), Outcome::Learned(0), "bound");
        assert!(rig.engine.armed().is_none(), "learn is over");
        let m = &rig.engine.mappings[0];
        assert_eq!(
            m.source,
            Source::MidiCc {
                device: Some("pad".into()),
                channel: 1,
                controller: 21
            },
            "the source remembers the device"
        );
        assert!(
            near(rig.value("speed")?, 5.0),
            "learning did not move the control"
        );
        // The fader is at the control's value, so it has picked it up.
        rig.cc(21, 66);
        rig.cc(21, 100);
        assert!(
            rig.value("speed")? > 7.0,
            "now it drives: {}",
            rig.value("speed")?
        );
        Ok(())
    }

    #[test]
    fn a_note_off_cannot_be_learned_so_a_pad_binds_on_its_press() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.engine.arm_new(Target::command("toggle_blackout"));
        assert_eq!(rig.note(36, false), Outcome::Ignored, "a stray release");
        assert!(rig.engine.armed().is_some(), "still armed");
        assert_eq!(rig.note(36, true), Outcome::Learned(0), "the press binds");
        Ok(())
    }

    #[test]
    fn osc_learn_binds_an_address_with_jump_takeover() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.engine.arm_new(Target::control("speed"));
        rig.osc("/1/fader1", Signal::Analog(0.3));
        assert_eq!(
            rig.engine.mappings[0].source,
            Source::Osc {
                address: "/1/fader1".into()
            },
            "address"
        );
        assert_eq!(rig.engine.mappings[0].takeover, Takeover::Jump, "OSC jumps");
        Ok(())
    }

    #[test]
    fn learning_a_source_that_is_taken_reports_a_conflict_and_changes_nothing() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(21, Target::control("speed"));
        rig.engine.arm_new(Target::control("glow"));
        assert_eq!(rig.cc(21, 64), Outcome::Conflict, "reported");
        assert_eq!(rig.engine.mappings.len(), 1, "no second mapping");
        let conflict = rig
            .engine
            .conflict()
            .ok_or_else(|| anyhow!("a pending conflict"))?;
        assert_eq!(conflict.existing, 0, "names the holder");
        assert!(rig.engine.armed().is_none(), "learn stopped");
        Ok(())
    }

    #[test]
    fn a_14_bit_faders_second_controller_is_taken() -> Result<()> {
        // CC 39 is the low half of a 14-bit CC 7.
        let mut rig = Rig::new()?;
        rig.map(7, Target::control("speed")).wide = true;
        rig.engine.arm_new(Target::control("glow"));
        assert_eq!(rig.cc(39, 64), Outcome::Conflict, "reported");
        assert_eq!(
            rig.engine.resolve_conflict(true),
            Some(0),
            "Replace takes the fader away"
        );
        assert_eq!(rig.engine.mappings.len(), 1, "only the new row");

        // The other way round: a 14-bit row learns CC 7 beside a CC 39.
        let mut rig = Rig::new()?;
        rig.map(39, Target::control("glow"));
        rig.map(1, Target::control("speed")).wide = true;
        rig.engine.arm_relearn(1);
        assert_eq!(rig.cc(7, 64), Outcome::Conflict, "reported as well");
        assert_eq!(rig.engine.resolve_conflict(true), Some(0), "and replaced");
        assert_eq!(rig.engine.mappings.len(), 1, "CC 39's row is gone");

        // The fader's own target learned again, its low half heard first.
        rig.engine.arm_new(Target::control("speed"));
        assert_eq!(rig.cc(39, 3), Outcome::Learned(0), "it has it already");
        Ok(())
    }

    #[test]
    fn answering_a_conflict_with_cancel_leaves_everything_as_it_was() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(21, Target::control("speed"));
        rig.engine.arm_new(Target::control("glow"));
        rig.cc(21, 64);
        assert_eq!(rig.engine.resolve_conflict(false), None, "cancelled");
        assert!(rig.engine.conflict().is_none(), "answered");
        assert_eq!(
            rig.engine.mappings[0].target,
            Target::control("speed"),
            "unchanged"
        );
        Ok(())
    }

    #[test]
    fn answering_a_conflict_with_replace_rebinds_the_source() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(21, Target::control("speed"));
        rig.map(22, Target::control("zoom"));
        rig.engine.arm_new(Target::control("glow"));
        rig.cc(21, 64);
        assert_eq!(
            rig.engine.resolve_conflict(true),
            Some(1),
            "the new mapping is last"
        );
        assert_eq!(rig.engine.mappings.len(), 2, "the old holder is gone");
        let targets: Vec<&Target> = rig.engine.mappings.iter().map(|m| &m.target).collect();
        assert_eq!(
            targets,
            vec![&Target::control("zoom"), &Target::control("glow")],
            "order"
        );
        Ok(())
    }

    #[test]
    fn relearning_a_row_keeps_its_shaping_and_moves_its_source() -> Result<()> {
        let mut rig = Rig::new()?;
        let m = rig.map(21, Target::control("speed"));
        m.range = [0.2, 0.8];
        m.curve = Curve::Log;
        rig.map(22, Target::control("glow"));
        rig.engine.arm_relearn(0);
        assert!(rig.engine.is_relearning(0), "armed on row 0");
        assert_eq!(rig.cc(30, 10), Outcome::Learned(0), "bound");
        assert_eq!(rig.engine.mappings[0].range, [0.2, 0.8], "range kept");
        assert_eq!(rig.engine.mappings[0].curve, Curve::Log, "curve kept");
        assert!(
            matches!(
                &rig.engine.mappings[0].source,
                Source::MidiCc { controller: 30, .. }
            ),
            "new source"
        );
        Ok(())
    }

    #[test]
    fn relearning_a_row_that_was_deleted_meanwhile_learns_nothing() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(21, Target::control("speed"));
        rig.engine.arm_relearn(0);
        rig.engine.mappings.clear();
        assert_eq!(
            rig.cc(30, 10),
            Outcome::Ignored,
            "no row to give the source to"
        );
        assert!(rig.engine.mappings.is_empty(), "nothing was bound");
        assert!(rig.engine.armed().is_none(), "learn is over");
        Ok(())
    }

    #[test]
    fn relearning_a_rows_own_source_is_not_a_conflict() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(21, Target::control("speed"));
        rig.engine.arm_relearn(0);
        assert_eq!(rig.cc(21, 10), Outcome::Learned(0), "same CC, same row");
        Ok(())
    }

    #[test]
    fn learning_the_same_source_for_the_same_target_is_a_quiet_success() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.engine.arm_new(Target::control("speed"));
        rig.cc(21, 1);
        rig.engine.arm_new(Target::control("speed"));
        assert_eq!(rig.cc(21, 1), Outcome::Learned(0), "already so");
        assert_eq!(rig.engine.mappings.len(), 1, "not duplicated");
        Ok(())
    }

    #[test]
    fn cancelling_learn_lets_messages_through_again() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(21, Target::control("speed")).takeover = Takeover::Jump;
        rig.engine.arm_new(Target::control("glow"));
        rig.engine.cancel_learn();
        assert_eq!(rig.cc(21, 127), Outcome::Applied(1), "normal again");
        Ok(())
    }

    #[test]
    fn a_macro_card_can_be_learned_like_any_target() -> Result<()> {
        let mut rig = Rig::new()?;
        let id = rig
            .engine
            .macros
            .add(Macro::new("Speed", Target::control("speed")));
        rig.engine.arm_new(Target::Macro { id });
        rig.cc(40, 0);
        assert_eq!(
            rig.engine.mappings[0].target,
            Target::Macro { id },
            "bound to the macro"
        );
        Ok(())
    }

    #[test]
    fn each_control_lists_the_sources_that_drive_it() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(21, Target::control("speed"));
        // The same source twice is listed once.
        rig.map(21, Target::control("speed"));
        rig.map(22, Target::control("glow")).enabled = false;
        let id = rig
            .engine
            .macros
            .add(Macro::new("Mode", Target::control("mode")));
        rig.map(23, Target::Macro { id });
        // An XY pad named without its component cannot be driven.
        rig.map(24, Target::control("pad"));
        rig.map(
            25,
            Target::Meta {
                name: "master".into(),
                component: None,
            },
        );
        let scene = rig.engine.sources_by_control(BankId::Scene, &rig.scene);
        let tags = |index: Option<usize>| -> Vec<String> {
            index
                .and_then(|index| scene.get(index))
                .map(|sources| sources.iter().map(Source::tag).collect())
                .unwrap_or_default()
        };
        assert_eq!(scene.len(), rig.scene.defs().len(), "one list per control");
        assert_eq!(tags(rig.scene.find("speed")), ["CC 21"], "listed once");
        assert!(
            tags(rig.scene.find("glow")).is_empty(),
            "a switched-off mapping"
        );
        assert_eq!(tags(rig.scene.find("mode")), ["CC 23"], "through its macro");
        assert!(tags(rig.scene.find("pad")).is_empty(), "no component");
        let meta = rig.engine.sources_by_control(BankId::Meta, &rig.meta);
        let master = rig.meta.find("master").ok_or_else(|| anyhow!("master"))?;
        assert_eq!(
            meta.get(master).map(Vec::len),
            Some(1),
            "the meta bank has its own"
        );
        assert!(
            scene
                .iter()
                .all(|sources| !sources.iter().any(|s| s.tag() == "CC 25")),
            "a meta mapping marks no scene control"
        );
        Ok(())
    }

    #[test]
    fn a_cc_button_let_go_while_its_control_was_away_presses_when_it_is_back() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map(1, Target::control("on"));
        rig.cc(1, 127);
        assert!(near(rig.value("on")?, 1.0), "pressed");
        // Another scene, without the control, plays while the button is
        // let go; then the first one again, as it loads.
        let first = std::mem::replace(&mut rig.scene, ControlBank::new(Vec::new())?);
        assert!(
            matches!(rig.cc(1, 0), Outcome::Unavailable(_)),
            "not in this scene"
        );
        rig.scene = first;
        let on = rig.scene.find("on").ok_or_else(|| anyhow!("on"))?;
        rig.scene.set(on, None, &[0.0]);
        rig.cc(1, 127);
        assert!(near(rig.value("on")?, 1.0), "the next press is a press");
        // A fader that stays up while its control is away does not press
        // when it comes back.
        let first = std::mem::replace(&mut rig.scene, ControlBank::new(Vec::new())?);
        rig.cc(1, 120);
        rig.scene = first;
        rig.scene.set(on, None, &[0.0]);
        rig.cc(1, 110);
        assert!(
            near(rig.value("on")?, 0.0),
            "still held, so not a new press"
        );
        Ok(())
    }

    #[test]
    fn a_pad_flips_a_slider_from_where_it_is() -> Result<()> {
        let mut rig = Rig::new()?;
        let source = Source::MidiNote {
            device: None,
            channel: 1,
            note: 41,
        };
        rig.engine
            .mappings
            .push(Mapping::new(source, Target::control("speed")));
        let press = |rig: &mut Rig| {
            rig.note(41, true);
            rig.note(41, false);
        };
        press(&mut rig);
        assert!(
            near(rig.value("speed")?, 10.0),
            "from the middle to the top"
        );
        press(&mut rig);
        assert!(near(rig.value("speed")?, 0.0), "and to the bottom");
        press(&mut rig);
        // A preset puts it back down behind the pad's back.
        let speed = rig.scene.find("speed").ok_or_else(|| anyhow!("speed"))?;
        rig.scene.set(speed, None, &[0.0]);
        press(&mut rig);
        assert!(near(rig.value("speed")?, 10.0), "one press moves it");
        // A narrow, inverted range still flips between its own ends.
        let mapping = &mut rig.engine.mappings[0];
        mapping.range = [0.50, 0.51];
        mapping.invert = true;
        press(&mut rig);
        assert!((rig.value("speed")? - 5.0).abs() < 1e-3, "one end");
        press(&mut rig);
        assert!((rig.value("speed")? - 5.1).abs() < 1e-3, "the other");
        press(&mut rig);
        assert!((rig.value("speed")? - 5.0).abs() < 1e-3, "and back");
        Ok(())
    }

    #[test]
    fn options_a_row_learned_away_from_no_longer_act() -> Result<()> {
        // A 14-bit pair, then an encoder, each taught an OSC fader: the MAP
        // pane hides both options for one, so they must not still apply.
        let mut rig = Rig::new()?;
        rig.map(1, Target::control("speed")).wide = true;
        rig.map(2, Target::control("glow")).encoder = crate::mapping::Encoder::TwosComplement;
        for (row, name, top) in [(0, "speed", 10.0), (1, "glow", 1.0)] {
            rig.engine.arm_relearn(row);
            let address = format!("/1/fader{row}");
            assert_eq!(
                rig.osc(&address, Signal::Analog(0.0)),
                Outcome::Learned(row),
                "learned"
            );
            rig.osc(&address, Signal::Analog(1.0));
            assert!(near(rig.value(name)?, top), "{name} follows the fader");
        }
        Ok(())
    }

    #[test]
    fn a_14_bit_row_changed_to_an_encoder_takes_its_clicks() -> Result<()> {
        // The pane hides "14-bit" once an encoder is chosen, still on.
        let mut rig = Rig::new()?;
        let mapping = rig.map(1, Target::control("speed"));
        mapping.wide = true;
        mapping.encoder = crate::mapping::Encoder::TwosComplement;
        assert_eq!(
            rig.engine.relative_sources().len(),
            1,
            "the hub sums its clicks"
        );
        rig.cc(1, 1);
        assert!(near(rig.value("speed")?, 5.1), "one click up");
        rig.cc(1, 127);
        assert!(near(rig.value("speed")?, 5.0), "one click down");
        Ok(())
    }

    // ------------------------------------------------- game controllers

    use crate::gamepad::{AxisMode, PadAxis, PadButton};

    fn stick(axis: PadAxis) -> Source {
        Source::PadAxis {
            device: Some("xbox".into()),
            axis,
        }
    }

    impl Rig {
        fn push(&mut self, axis: PadAxis, value: f32) -> Outcome {
            self.send(stick(axis), Signal::Push(value))
        }

        fn pad(&mut self, button: PadButton, down: bool) -> Outcome {
            let source = Source::PadButton {
                device: Some("xbox".into()),
                button,
            };
            self.send(source, Signal::Button(down))
        }

        /// A second of frames at `fps`.
        fn second(&mut self, fps: u16) {
            for _ in 0..fps {
                let mut banks = Banks {
                    scene: Some(&mut self.scene),
                    meta: Some(&mut self.meta),
                };
                self.engine
                    .tick(1.0 / f32::from(fps), &mut banks, &mut self.out);
            }
        }

        fn map_axis(&mut self, axis: PadAxis, target: Target) -> &mut Mapping {
            self.engine.mappings.push(Mapping::new(stick(axis), target));
            let last = self.engine.mappings.len() - 1;
            &mut self.engine.mappings[last]
        }

        fn at(&self, control: usize, component: usize) -> f32 {
            self.scene.target(control).map_or(-1.0, |v| v[component])
        }
    }

    /// Closer than a frame's worth of a push.
    fn close_to(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn a_stick_moves_a_slider_while_pushed_and_leaves_it_when_let_go() -> Result<()> {
        for fps in [30, 60, 144] {
            let mut rig = Rig::new()?;
            rig.map_axis(PadAxis::LeftX, Target::control("speed")).speed = 0.25;
            assert_eq!(rig.at(0, 0), 5.0, "the default");
            assert_eq!(rig.push(PadAxis::LeftX, 1.0), Outcome::Applied(1), "pushed");
            assert_eq!(rig.at(0, 0), 5.0, "no jump");
            rig.second(fps);
            assert!(
                close_to(rig.at(0, 0), 7.5),
                "a quarter of 0..10 in a second at {fps} fps: {}",
                rig.at(0, 0)
            );
            rig.push(PadAxis::LeftX, 0.0);
            rig.second(fps);
            assert!(close_to(rig.at(0, 0), 7.5), "it stays");
            rig.push(PadAxis::LeftX, -1.0);
            for _ in 0..4 {
                rig.second(fps);
            }
            assert_eq!(rig.at(0, 0), 0.0, "and stops at the end");
        }
        Ok(())
    }

    #[test]
    fn half_a_push_is_slower_and_inverting_turns_it_round() -> Result<()> {
        let mut rig = Rig::new()?;
        let mapping = rig.map_axis(PadAxis::LeftY, Target::control("speed"));
        mapping.speed = 0.4;
        mapping.dead_zone = Some(0.05);
        mapping.invert = true;
        // Half way between the dead zone's edge and all the way.
        rig.push(PadAxis::LeftY, 0.5);
        rig.second(60);
        assert!(close_to(rig.at(0, 0), 3.0), "{}", rig.at(0, 0));
        Ok(())
    }

    #[test]
    fn a_stick_in_its_dead_zone_moves_nothing() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map_axis(PadAxis::LeftX, Target::control("speed"));
        assert_eq!(rig.push(PadAxis::LeftX, 0.14), Outcome::Applied(0), "rest");
        rig.second(60);
        assert_eq!(rig.at(0, 0), 5.0, "nothing moved");
        // Nor does a stick that follows its position hold the control in the
        // middle against the mouse.
        rig.engine.mappings[0].axis = Some(AxisMode::Position);
        rig.scene.set(0, None, &[9.0]);
        for noise in [0.1, -0.12, 0.08] {
            rig.push(PadAxis::LeftX, noise);
        }
        assert_eq!(rig.at(0, 0), 9.0, "the mouse's value stays");
        Ok(())
    }

    #[test]
    fn a_trigger_follows_its_position_and_a_stick_can() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map_axis(PadAxis::RightTrigger, Target::control("speed"))
            .takeover = Takeover::Jump;
        rig.push(PadAxis::RightTrigger, 1.0);
        assert_eq!(rig.at(0, 0), 10.0, "pulled");
        rig.push(PadAxis::RightTrigger, 0.0);
        assert_eq!(rig.at(0, 0), 0.0, "let go");
        let mapping = rig.map_axis(PadAxis::RightX, Target::control("speed"));
        mapping.axis = Some(AxisMode::Position);
        mapping.takeover = Takeover::Jump;
        rig.push(PadAxis::RightX, 1.0);
        assert_eq!(rig.at(0, 0), 10.0, "right");
        rig.push(PadAxis::RightX, 0.0);
        assert_eq!(rig.at(0, 0), 5.0, "the middle");
        rig.second(60);
        assert_eq!(rig.at(0, 0), 5.0, "a position does not run on");
        Ok(())
    }

    #[test]
    fn pad_buttons_toggle_press_step_and_run_commands() -> Result<()> {
        let mut rig = Rig::new()?;
        for (button, target) in [
            (PadButton::South, Target::control("on")),
            (PadButton::East, Target::control("flash")),
            (PadButton::DPadRight, Target::control("mode")),
            (PadButton::Start, Target::command("next_scene")),
            (PadButton::LeftShoulder, Target::FavSlot { slot: 2 }),
        ] {
            let source = Source::PadButton {
                device: None,
                button,
            };
            rig.engine.mappings.push(Mapping::new(source, target));
        }
        for button in PadButton::ALL {
            rig.pad(button, true);
            rig.pad(button, false);
        }
        assert_eq!(rig.at(2, 0), 1.0, "the toggle is on");
        assert_eq!(rig.scene.presses(3), 1, "the bang fired once");
        assert_eq!(rig.at(4, 0), 1.0, "the next option");
        rig.out.sort_by_key(|output| format!("{output:?}"));
        assert_eq!(
            rig.out,
            [Output::Command("next_scene".into()), Output::FavSlot(2)],
            "each once"
        );
        Ok(())
    }

    #[test]
    fn a_stick_is_a_button_to_what_is_only_on_or_off() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map_axis(PadAxis::LeftY, Target::command("next_scene"));
        rig.map_axis(PadAxis::LeftY, Target::command("previous_scene"))
            .invert = true;
        rig.map_axis(PadAxis::RightX, Target::control("mode"));
        rig.map_axis(PadAxis::RightTrigger, Target::control("on"));
        for value in [0.3, 0.9, 1.0, 0.9, 0.0, -1.0, 0.0] {
            rig.push(PadAxis::LeftY, value);
            rig.second(10);
        }
        assert_eq!(
            rig.out,
            [
                Output::Command("next_scene".into()),
                Output::Command("previous_scene".into())
            ],
            "up once, down once, and nothing at rest"
        );
        for value in [1.0, 0.0, 1.0, 0.0, -1.0, 0.0] {
            rig.push(PadAxis::RightX, value);
        }
        assert_eq!(rig.at(4, 0), 1.0, "two options on and one back");
        rig.push(PadAxis::RightTrigger, 1.0);
        rig.push(PadAxis::RightTrigger, 0.0);
        assert_eq!(rig.at(2, 0), 1.0, "a pull flips a toggle, and it stays");
        Ok(())
    }

    #[test]
    fn learn_takes_a_push_or_a_press_and_not_a_resting_thumb() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.engine.arm_new(Target::control("speed"));
        assert_eq!(rig.push(PadAxis::LeftX, 0.3), Outcome::Ignored, "a thumb");
        assert_eq!(
            rig.push(PadAxis::LeftX, -0.6),
            Outcome::Learned(0),
            "a push"
        );
        assert_eq!(rig.engine.mappings[0].source, stick(PadAxis::LeftX), "it");
        assert!(rig.engine.mappings[0].is_rate(), "push to move");
        rig.engine.arm_new(Target::control("on"));
        assert_eq!(rig.pad(PadButton::North, false), Outcome::Ignored, "up");
        assert_eq!(rig.pad(PadButton::North, true), Outcome::Learned(1), "down");
        rig.engine.arm_new(Target::control("glow"));
        assert_eq!(rig.push(PadAxis::LeftX, 1.0), Outcome::Conflict, "taken");
        assert_eq!(rig.engine.resolve_conflict(true), Some(1), "replaced");
        assert_eq!(rig.engine.mappings.len(), 2, "the old one is gone");
        rig.engine.arm_relearn(1);
        assert_eq!(
            rig.push(PadAxis::LeftTrigger, 0.9),
            Outcome::Learned(1),
            "another source"
        );
        assert!(!rig.engine.mappings[1].is_rate(), "a trigger follows");
        assert_eq!(rig.engine.mappings[1].takeover, Takeover::Jump, "at once");
        Ok(())
    }

    #[test]
    fn a_stick_learned_for_an_xy_pad_drives_both_ways() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.scene.set(5, None, &[0.5, 5.0]);
        rig.engine.arm_new(Target::control("pad"));
        assert_eq!(
            rig.push(PadAxis::RightY, 1.0),
            Outcome::Learned(1),
            "learned"
        );
        assert_eq!(rig.engine.mappings.len(), 2, "one for each way");
        rig.push(PadAxis::RightX, -1.0);
        rig.push(PadAxis::RightY, 1.0);
        rig.second(60);
        rig.second(60);
        assert_eq!((rig.at(5, 0), rig.at(5, 1)), (0.0, 10.0), "a corner");
        // Again is no second pair, and for something else it is asked about.
        rig.engine.arm_new(Target::control("pad"));
        rig.push(PadAxis::RightX, 1.0);
        assert_eq!(rig.engine.mappings.len(), 2, "already there");
        rig.engine.mappings.clear();
        rig.map_axis(PadAxis::RightY, Target::control("speed"));
        rig.engine.arm_new(Target::control("pad"));
        assert_eq!(
            rig.push(PadAxis::RightX, 1.0),
            Outcome::Conflict,
            "Y is taken"
        );
        assert_eq!(
            rig.engine
                .conflict()
                .map(|c| (c.source.clone(), c.existing)),
            Some((stick(PadAxis::RightY), 0)),
            "it says which"
        );
        rig.engine.resolve_conflict(true);
        let targets: Vec<String> = rig
            .engine
            .mappings
            .iter()
            .map(|m| m.target.label())
            .collect();
        assert_eq!(targets.len(), 2, "{targets:?}");
        assert!(!targets.contains(&"speed".to_string()), "{targets:?}");
        // A trigger has one direction, and stays one mapping.
        rig.engine.mappings.clear();
        rig.engine.arm_new(Target::control("pad"));
        rig.push(PadAxis::LeftTrigger, 1.0);
        assert_eq!(rig.engine.mappings.len(), 1, "one");
        Ok(())
    }

    #[test]
    fn nothing_runs_on_when_a_stick_is_let_go_unheard() -> Result<()> {
        let pushed = || -> Result<Rig> {
            let mut rig = Rig::new()?;
            rig.map_axis(PadAxis::LeftX, Target::control("speed"));
            rig.push(PadAxis::LeftX, 1.0);
            Ok(rig)
        };
        // Its mapping was off when it was let go.
        let mut rig = pushed()?;
        rig.engine.mappings[0].enabled = false;
        rig.second(10);
        rig.push(PadAxis::LeftX, 0.0);
        rig.engine.mappings[0].enabled = true;
        rig.second(10);
        assert_eq!(rig.at(0, 0), 5.0, "off");
        // Learn was listening.
        let mut rig = pushed()?;
        rig.engine.arm_new(Target::control("glow"));
        rig.push(PadAxis::LeftX, 0.0);
        rig.engine.cancel_learn();
        rig.second(10);
        assert_eq!(rig.at(0, 0), 5.0, "learn");
        // The pad went away.
        let mut rig = pushed()?;
        rig.engine.pad_lost("another pad");
        rig.second(1);
        assert!(rig.at(0, 0) > 5.0, "not this one");
        let at = rig.at(0, 0);
        rig.engine.pad_lost("xbox");
        rig.second(10);
        assert_eq!(rig.at(0, 0), at, "unplugged");
        // The scene without the control was playing.
        let mut rig = pushed()?;
        let mut elsewhere = Banks {
            scene: None,
            meta: None,
        };
        let mut out = Vec::new();
        rig.engine.handle(
            &stick(PadAxis::LeftX),
            Signal::Push(0.0),
            &mut elsewhere,
            &mut out,
        );
        rig.second(10);
        assert_eq!(rig.at(0, 0), 5.0, "another scene");
        Ok(())
    }

    #[test]
    fn a_stick_steps_the_decks_blend_mode_and_a_trigger_places_it() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map_axis(PadAxis::LeftX, Target::DeckMode);
        for push in [1.0, 0.0, -1.0] {
            rig.push(PadAxis::LeftX, push);
            rig.second(60);
        }
        let steps = [
            Output::DeckMode(Pick::Step(1)),
            Output::DeckMode(Pick::Step(-1)),
        ];
        assert_eq!(rig.out, steps, "one mode a push, however long it is held");

        let mut rig = Rig::new()?;
        rig.map_axis(PadAxis::LeftTrigger, Target::DeckMode);
        rig.push(PadAxis::LeftTrigger, 1.0);
        assert_eq!(
            rig.out.last(),
            Some(&Output::DeckMode(Pick::At(u16::MAX))),
            "a trigger is a place along the modes"
        );
        Ok(())
    }

    #[test]
    fn a_stick_moves_the_staged_deck_from_where_it_is() -> Result<()> {
        let mut rig = Rig::new()?;
        rig.map_axis(PadAxis::LeftX, Target::Deck).speed = 0.5;
        rig.engine.set_faders(Faders {
            deck: Some(0.25),
            ..Faders::default()
        });
        rig.push(PadAxis::LeftX, 1.0);
        assert!(rig.out.is_empty(), "no jump: {:?}", rig.out);
        rig.second(60);
        let Some(Output::DeckMix(mix)) = rig.out.last() else {
            return Err(anyhow!("no mix: {:?}", rig.out));
        };
        assert!(close_to(f32::from(*mix) / 65535.0, 0.75), "{mix}");
        Ok(())
    }

    #[test]
    fn a_stick_moves_an_edge_of_the_frequency_window_from_where_it_is() -> Result<()> {
        let mut rig = Rig::new()?;
        let edge = WindowEdge::High;
        rig.map_axis(PadAxis::LeftX, Target::Window { edge }).speed = 0.5;
        rig.engine.set_faders(Faders {
            window: [Some(0.1), Some(0.25)],
            ..Faders::default()
        });
        rig.push(PadAxis::LeftX, 1.0);
        assert!(rig.out.is_empty(), "no jump: {:?}", rig.out);
        rig.second(60);
        let Some(Output::Window(WindowEdge::High, place)) = rig.out.last() else {
            return Err(anyhow!("no edge: {:?}", rig.out));
        };
        assert!(close_to(f32::from(*place) / 65535.0, 0.75), "{place}");
        Ok(())
    }
}

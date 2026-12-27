// ============================================================================
// Module:       strobe_scene::control::runtime
// Description:  Per-frame control state: targets set by the UI, MIDI or a
//               script, and the outputs smoothing, speed and bangs produce.
//
// Dependencies: crate::control::{def, kind, react}, crate::names
// ============================================================================

//! The control runtime.
//!
//! Every control has a *target* — what the UI, a MIDI knob or a script
//! last asked for — and an *output*, which is what the shader sees. For a
//! plain slider they are the same number. For everything else the output
//! is a function of the target and time, advanced once per frame by
//! [`ControlBank::tick`]:
//!
//! - **smooth** eases the output toward the target. Synesthesia documents
//!   this as "roughly `1 / PARAMS` frames to transition", which is a
//!   per-frame exponential step of `PARAMS`. Stepping per *frame* makes the
//!   feel depend on frame rate — a scene tuned at 60 fps would be twice as
//!   sluggish on a laptop holding 30 — so the step here is per sixtieth of
//!   a second: `alpha = 1 - (1 - PARAMS)^(dt * 60)`. At 60 fps that is
//!   exactly `PARAMS`; at any other rate it covers the same ground in the
//!   same wall-clock time.
//! - **speed** integrates: the target is a rate per second. The sum is
//!   kept in `f64` and only the shader's copy is `f32` (D390): an `f32`
//!   sum hours into a show rounds every frame's step to its own coarse
//!   spacing, so the pace drifts, and a control slowed after running fast
//!   stops moving at all.
//! - **bang** outputs `MAX` for exactly one frame per press, then `MIN`;
//!   presses between frames are counted, never lost. `bang smooth` jumps
//!   to `MAX` on the frame that takes a press and decays at the smoothing
//!   step after (D702); `bang counter` adds one per press.
//!
//! A control can also have a *reaction* ([`super::react`], D1219): a push
//! from the music or an LFO, worked out each tick and added on the way to
//! the shader. The target never holds it.
//!
//! Nothing here allocates per frame; [`ControlBank::tick`] walks two
//! fixed-size vectors, and a write ([`ControlBank::set`] and its
//! normalised and gliding forms) works in ranges and fixed arrays, so a
//! script that writes a control every frame allocates nothing (D720).

use crate::control::def::{ControlDef, MAX_DIMENSIONS, Values};
use crate::control::kind::{Bang, ControlKind, Mode};
use crate::control::react::{Push, Reaction, Signals, Slot};
use crate::error::SceneError;
use std::collections::HashMap;
use std::sync::Arc;

/// The live state of one control.
#[derive(Debug, Clone, PartialEq)]
struct State {
    /// What was last asked for, in raw units (dropdown: the index).
    target: Values,
    /// What the shader sees.
    output: Values,
    /// Bang presses not yet consumed by a tick.
    presses: u32,
    /// Bang counter total.
    count: f32,
    /// `traveler`: the rate, easing toward the target.
    rate: Values,
    /// `speed` and `traveler`: the integral, of which `output` is the
    /// rounded copy (D390). Never wrapped: what a shader does with it is
    /// its own affair, as with `TIME`.
    integral: [f64; MAX_DIMENSIONS],
    /// A glide a macro asked for (D227): the output eases to the target
    /// with this time constant, in seconds, whatever the control's own
    /// smoothing, until another write or arrival ends it.
    glide: Option<f32>,
}

/// What a control's reaction asks of one [`step`].
#[derive(Debug, Clone, Copy)]
struct Aim {
    /// A `speed` control's rate and a dropdown's option, pushed; for
    /// everything else the operator's target.
    target: Values,
    /// A `traveler`'s rate for this step, already eased and pushed.
    rate: Option<Values>,
}

/// The reactions of a bank that has any.
#[derive(Debug, Clone)]
struct Reactions {
    /// By control index, as long as the bank's definitions.
    slots: Vec<Option<Slot>>,
}

/// A control's value as the shader sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UniformValue {
    /// `float`.
    Float(f32),
    /// `vec2`.
    Vec2([f32; 2]),
    /// `vec3`.
    Vec3([f32; 3]),
}

/// Every control of one scene instance, by index, by exact name and by
/// normalised name.
#[derive(Debug, Clone)]
pub struct ControlBank {
    /// Shared, and never changed once built: the control window holds a
    /// handle to them while it lends the bank out to a widget, instead of
    /// copying a definition each frame (D800).
    defs: Arc<[ControlDef]>,
    states: Vec<State>,
    by_name: HashMap<String, usize>,
    by_exact: HashMap<String, usize>,
    /// What moves controls by itself; `None` while nothing does, so a bank
    /// without reactions ticks exactly as it did before they existed
    /// (D1219).
    reactions: Option<Box<Reactions>>,
    /// Controls nothing but the operator may move ([`Self::keep_still`]).
    still: Vec<usize>,
}

impl ControlBank {
    /// Builds the bank from validated definitions, each at its default.
    ///
    /// Fails only on two controls with exactly the same name. Two names
    /// that normalise to the same key (`in_or_out` and `inOrOut`) are legal
    /// GLSL and a real Synesthesia scene has them (D196): [`Self::find`]
    /// prefers the exact name, and the normalised key reaches the first.
    pub fn new(defs: Vec<ControlDef>) -> Result<Self, SceneError> {
        let mut by_name = HashMap::with_capacity(defs.len());
        let mut by_exact = HashMap::with_capacity(defs.len());
        for (index, def) in defs.iter().enumerate() {
            if by_exact.insert(def.name.clone(), index).is_some() {
                return Err(SceneError::NameCollision {
                    first: def.name.clone(),
                    second: def.name.clone(),
                });
            }
            by_name
                .entry(crate::names::normalize(&def.name))
                .or_insert(index);
        }
        let states = defs.iter().map(initial_state).collect();
        Ok(Self {
            defs: defs.into(),
            states,
            by_name,
            by_exact,
            reactions: None,
            still: Vec::new(),
        })
    }

    /// Refuses control `name` a reaction, whoever asks: the meta bank's
    /// master is the operator's fader alone (D1222).
    pub fn keep_still(&mut self, name: &str) {
        if let Some(&index) = self.by_exact.get(name) {
            self.clear_reaction(index);
            self.still.push(index);
        }
    }

    /// Whether control `index` may be given a reaction.
    pub fn can_react(&self, index: usize) -> bool {
        index < self.states.len() && !self.still.contains(&index)
    }

    /// What moves control `index` by itself, if anything does.
    pub fn reaction(&self, index: usize) -> Option<&Reaction> {
        self.slot(index).map(|slot| &slot.reaction)
    }

    /// Whether anything in the bank reacts.
    pub fn reacts(&self) -> bool {
        self.reactions.is_some()
    }

    /// Every control that reacts, by index.
    pub fn reactions(&self) -> impl Iterator<Item = (usize, &Reaction)> {
        self.reactions
            .iter()
            .flat_map(|reactions| reactions.slots.iter().enumerate())
            .filter_map(|(index, slot)| slot.as_ref().map(|slot| (index, &slot.reaction)))
    }

    /// Makes control `index` react, or changes how it does. The numbers are
    /// put into their ranges. The control's target is not touched. A
    /// control that is kept still ([`Self::can_react`]) stays so.
    pub fn set_reaction(&mut self, index: usize, reaction: Reaction) {
        if !self.can_react(index) {
            return;
        }
        let Some(state) = self.states.get(index) else {
            return;
        };
        let (output, target) = (state.output, state.target);
        let count = self.states.len();
        let reactions = self.reactions.get_or_insert_with(|| {
            Box::new(Reactions {
                slots: vec![None; count],
            })
        });
        if let Some(slot) = reactions.slots.get_mut(index) {
            match slot {
                Some(slot) => slot.retune(reaction),
                None => *slot = Some(Slot::new(reaction, output, target)),
            }
        }
    }

    /// Stops control `index` reacting: from here on its output is its own
    /// again. Returns what it was doing.
    pub fn clear_reaction(&mut self, index: usize) -> Option<Reaction> {
        let reactions = self.reactions.as_deref_mut()?;
        let gone = reactions.slots.get_mut(index)?.take()?;
        if reactions.slots.iter().all(Option::is_none) {
            self.reactions = None;
        }
        Some(gone.reaction)
    }

    /// Stops every reaction in the bank.
    pub fn clear_reactions(&mut self) {
        self.reactions = None;
    }

    /// Plays control `index`'s event reaction once on the next tick, so a
    /// person sees what a drop will do without waiting for one.
    pub fn try_reaction(&mut self, index: usize) {
        if let Some(Some(slot)) = self
            .reactions
            .as_deref_mut()
            .and_then(|reactions| reactions.slots.get_mut(index))
        {
            slot.try_now();
        }
    }

    /// Where control `index`'s reaction has it now, in the units it is set
    /// in (a `speed` control's rate, a dropdown's option), beside
    /// [`Self::target`], where the operator has it. `None` when nothing
    /// moves it.
    pub fn live(&self, index: usize) -> Option<&Values> {
        self.slot(index).map(|slot| &slot.shown)
    }

    /// How far along control `index`'s reaction is, `0..1` (`-1..1` for an
    /// LFO that swings both ways), before its amount.
    pub fn reaction_value(&self, index: usize) -> Option<f32> {
        self.slot(index).map(Slot::value)
    }

    /// Where control `index`'s reaction is in its turn, `0..1`: 0 for one
    /// that neither steps along nor is an LFO.
    pub fn reaction_place(&self, index: usize) -> Option<f32> {
        self.slot(index).map(Slot::place)
    }

    fn slot(&self, index: usize) -> Option<&Slot> {
        self.reactions.as_deref()?.slots.get(index)?.as_ref()
    }

    /// Lets [`Self::find`] reach the control called `target` by `alias`
    /// too, after the exact and normalised names. The meta bank uses it to
    /// keep names it has renamed working for scripts, mappings and presets
    /// (D578). Returns `false`, changing nothing, when `target` is not a
    /// control or `alias` already finds one.
    pub fn alias(&mut self, alias: &str, target: &str) -> bool {
        let Some(&index) = self.by_exact.get(target) else {
            return false;
        };
        let key = crate::names::normalize(alias);
        if self.by_exact.contains_key(alias) || self.by_name.contains_key(&key) {
            return false;
        }
        self.by_name.insert(key, index);
        true
    }

    /// The definitions, in declaration order.
    pub fn defs(&self) -> &[ControlDef] {
        &self.defs
    }

    /// The definitions as a shared handle: a reference count, not a copy,
    /// for a caller that must keep reading a definition while it changes
    /// the bank. Two banks that answer the same handle (`Arc::ptr_eq`) have
    /// the same definitions, so it also keys what a caller derives from
    /// them (D800).
    pub fn shared_defs(&self) -> Arc<[ControlDef]> {
        Arc::clone(&self.defs)
    }

    /// The index of the control `name` matches, by the JavaScript API's rule.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.by_exact
            .get(name)
            .or_else(|| self.by_name.get(&crate::names::normalize(name)))
            .copied()
    }

    /// The target of control `index` (what the UI should show).
    pub fn target(&self, index: usize) -> Option<&Values> {
        self.states.get(index).map(|state| &state.target)
    }

    /// Presses of bang `index` that the next tick has yet to take: a UI
    /// that draws a copy of a bank tells a press from this (D513).
    pub fn presses(&self, index: usize) -> u32 {
        self.states.get(index).map_or(0, |state| state.presses)
    }

    /// The output of control `index` (what the shader sees), its reaction
    /// included.
    pub fn output(&self, index: usize) -> Option<&Values> {
        match self.slot(index) {
            Some(slot) => Some(&slot.output),
            None => self.states.get(index).map(|state| &state.output),
        }
    }

    /// Sets control `index`'s target in raw units, clamped into range.
    ///
    /// `dimension` limits the write to one component; otherwise `values`
    /// fills components from the first. For a toggle, a value nearer `MAX`
    /// is on; for a bang, any write is a press; for a dropdown the value is
    /// an option index.
    pub fn set(&mut self, index: usize, dimension: Option<usize>, values: &[f32]) {
        let (Some(def), Some(state)) = (self.defs.get(index), self.states.get_mut(index)) else {
            return;
        };
        state.glide = None;
        if let ControlKind::Bang(_) = def.kind {
            state.presses = state.presses.saturating_add(1);
            return;
        }
        let Some(slots) = write_slots(def.dims(), dimension, values.len()) else {
            return;
        };
        for (slot, value) in slots.zip(values.iter()) {
            let value = match def.kind {
                ControlKind::Toggle { .. } => {
                    if def.normalize(slot, *value) >= 0.5 {
                        def.max[slot]
                    } else {
                        def.min[slot]
                    }
                }
                // NaN selects the first option, as a slider clamps it to
                // its low end; kept, it would show and save as NaN.
                ControlKind::Dropdown { .. } if value.is_nan() => 0.0,
                ControlKind::Dropdown { .. } => value.round().clamp(0.0, def.max[slot]),
                ControlKind::Slider(_)
                | ControlKind::Knob(_)
                | ControlKind::Xy(_)
                | ControlKind::Color { .. }
                | ControlKind::Bang(_) => def.clamp(slot, *value),
            };
            if let Some(target) = state.target.get_mut(slot) {
                *target = value;
            }
        }
    }

    /// As [`Self::set`], with values in `0..1` across each component's range.
    pub fn set_normalized(&mut self, index: usize, dimension: Option<usize>, values: &[f32]) {
        let Some(def) = self.defs.get(index) else {
            return;
        };
        let (raw, len) = denormalized(def, dimension.unwrap_or(0), values);
        self.set(index, dimension, raw.get(..len).unwrap_or_default());
    }

    /// As [`Self::set_normalized`], with the output gliding to the new
    /// target over about `seconds` (a time constant), even on a control
    /// that would snap (D227). The glide lasts until the output arrives or
    /// anything else writes the control. A speed or traveler control, a bang
    /// and a dropdown take the write as usual.
    pub fn set_normalized_gliding(
        &mut self,
        index: usize,
        dimension: Option<usize>,
        values: &[f32],
        seconds: f32,
    ) {
        self.set_normalized(index, dimension, values);
        let (Some(def), Some(state)) = (self.defs.get(index), self.states.get_mut(index)) else {
            return;
        };
        let glides = matches!(
            def.kind,
            ControlKind::Slider(Mode::Plain | Mode::Smooth)
                | ControlKind::Knob(Mode::Plain | Mode::Smooth)
                | ControlKind::Xy(Mode::Plain | Mode::Smooth)
                | ControlKind::Color { .. }
        );
        if glides && seconds.is_finite() && seconds > 0.0 {
            state.glide = Some(seconds);
        }
    }

    /// Presses a bang, or flips a toggle.
    pub fn press(&mut self, index: usize) {
        let Some(def) = self.defs.get(index) else {
            return;
        };
        match def.kind {
            ControlKind::Toggle { .. } => {
                let on = self
                    .states
                    .get(index)
                    .is_some_and(|state| def.normalize(0, state.target[0]) >= 0.5);
                let next = if on { def.min[0] } else { def.max[0] };
                self.set(index, Some(0), &[next]);
            }
            ControlKind::Bang(_) => self.set(index, None, &[]),
            ControlKind::Slider(_)
            | ControlKind::Knob(_)
            | ControlKind::Xy(_)
            | ControlKind::Color { .. }
            | ControlKind::Dropdown { .. } => {}
        }
    }

    /// Points control `index`'s target back at its default.
    ///
    /// Unlike [`Self::reset`] this does not touch the output, so a smoothed
    /// control eases home instead of jumping, and a `speed` control keeps
    /// the position it has integrated to. A bang has no default to return
    /// to and is left alone.
    pub fn set_default(&mut self, index: usize) {
        let Some(def) = self.defs.get(index) else {
            return;
        };
        if matches!(def.kind, ControlKind::Bang(_)) {
            return;
        }
        let default = def.default;
        self.set(index, None, &default[..def.dims()]);
    }

    /// Sets control `index`'s target to a random point in its range.
    ///
    /// `unit` supplies the randomness, one call per component, each in
    /// `0..1`; the bank owns no generator so that a seeded script host
    /// stays reproducible. A bang is left alone: a random press is not a
    /// value.
    pub fn randomize(&mut self, index: usize, mut unit: impl FnMut() -> f32) {
        let Some(def) = self.defs.get(index) else {
            return;
        };
        if matches!(def.kind, ControlKind::Bang(_)) {
            return;
        }
        let dims = def.dims();
        let mut positions = [0.0_f32; MAX_DIMENSIONS];
        for position in positions.iter_mut().take(dims) {
            *position = unit();
        }
        self.set_normalized(index, None, &positions[..dims]);
    }

    /// Returns control `index` to its default. What it reacts to stays.
    pub fn reset(&mut self, index: usize) {
        if let (Some(def), Some(state)) = (self.defs.get(index), self.states.get_mut(index)) {
            *state = initial_state(def);
        }
    }

    /// Takes `from`'s state (target and output, so nothing re-smooths) for
    /// every control still at its default target here that `from` has with
    /// an identical definition. A control already moved here keeps its
    /// value, and so does one that reacts here; a control that is taken
    /// brings its reaction, still running (D1222). Returns how many were
    /// taken.
    ///
    /// This is the meta hand-over (D207): a scene going live keeps the
    /// output-wide settings the operator had, except what its own preset,
    /// cue or script set. Called once per scene change, never per frame.
    pub fn carry_unchanged_from(&mut self, from: &ControlBank) -> usize {
        let mut taken = 0;
        let mut bring: Vec<(usize, Slot)> = Vec::new();
        for (index, (def, state)) in self.defs.iter().zip(self.states.iter_mut()).enumerate() {
            let reacts = self
                .reactions
                .as_deref()
                .is_some_and(|mine| matches!(mine.slots.get(index), Some(Some(_))));
            if reacts || state.target != initial_state(def).target {
                continue;
            }
            let theirs = from
                .by_exact
                .get(&def.name)
                .filter(|&&i| from.defs.get(i) == Some(def))
                .and_then(|&i| Some((from.states.get(i)?, from.slot(i))));
            let Some((theirs, slot)) = theirs else {
                continue;
            };
            if theirs != state || slot.is_some() {
                *state = theirs.clone();
                taken += 1;
            }
            if let Some(slot) = slot {
                bring.push((index, slot.clone()));
            }
        }
        for (index, slot) in bring {
            self.set_reaction(index, slot.reaction);
            if let Some(mine) = self
                .reactions
                .as_deref_mut()
                .and_then(|reactions| reactions.slots.get_mut(index))
            {
                *mine = Some(slot);
            }
        }
        taken
    }

    /// Takes on the whole state of every control that `from` also has,
    /// defined the same: targets, outputs, speed integrals and reactions.
    /// For a paused scene reloaded at the moment it stopped (D1343); a
    /// control whose definition changed keeps what it loaded with.
    pub fn carry_all_from(&mut self, from: &ControlBank) {
        let mut bring: Vec<(usize, Option<Slot>)> = Vec::new();
        for (index, (def, state)) in self.defs.iter().zip(self.states.iter_mut()).enumerate() {
            let theirs = from
                .by_exact
                .get(&def.name)
                .filter(|&&i| from.defs.get(i) == Some(def))
                .and_then(|&i| Some((from.states.get(i)?, from.slot(i))));
            let Some((theirs, slot)) = theirs else {
                continue;
            };
            *state = theirs.clone();
            bring.push((index, slot.cloned()));
        }
        for (index, slot) in bring {
            let Some(slot) = slot else {
                self.clear_reaction(index);
                continue;
            };
            self.set_reaction(index, slot.reaction);
            if let Some(mine) = self
                .reactions
                .as_deref_mut()
                .and_then(|reactions| reactions.slots.get_mut(index))
            {
                *mine = Some(slot);
            }
        }
    }

    /// Advances every output by `dt` seconds.
    pub fn tick(&mut self, dt: f32) {
        self.tick_at(dt, 1.0);
    }

    /// Advances every output by `dt` seconds, with `speed` controls
    /// integrating at `rate` times their value instead of once (D246). A
    /// Shadertoy import passes its clock's rate, so a speed control that
    /// replaced an `iTime * k` term keeps following `st_speed` and
    /// `st_audio_time` as `iTime` does; everything else passes 1. Smoothing
    /// and glides stay on real time. A rate that is not a finite number
    /// counts as 1, and a negative one as 0. Reactions hear silence.
    pub fn tick_at(&mut self, dt: f32, rate: f32) {
        self.tick_with(dt, rate, &Signals::SILENT);
    }

    /// [`Self::tick_at`], with the music `signals` holds for the controls
    /// that react to it (D1219). With nothing reacting the signals are not
    /// read.
    pub fn tick_with(&mut self, dt: f32, rate: f32, signals: &Signals) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let rate = if rate.is_finite() { rate.max(0.0) } else { 1.0 };
        let controls = self.defs.iter().zip(self.states.iter_mut());
        let Some(reactions) = self.reactions.as_deref_mut() else {
            for (def, state) in controls {
                step(def, state, dt, rate, None);
            }
            return;
        };
        for (index, ((def, state), slot)) in controls.zip(&mut reactions.slots).enumerate() {
            let Some(slot) = slot else {
                step(def, state, dt, rate, None);
                continue;
            };
            let push = slot.step(dt, signals, index as u32);
            let aim = aim(def, state, dt, slot, push);
            step(def, state, dt, rate, Some(&aim));
            slot.settle(def, &state.output, &state.target, push);
        }
    }

    /// Every control's uniform name and current output.
    pub fn uniforms(&self) -> impl Iterator<Item = (&str, UniformValue)> {
        self.defs
            .iter()
            .zip(self.states.iter())
            .enumerate()
            .map(|(index, (def, state))| {
                let [a, b, c] = self.slot(index).map_or(state.output, |slot| slot.output);
                let value = match def.dims() {
                    2 => UniformValue::Vec2([a, b]),
                    3 => UniformValue::Vec3([a, b, c]),
                    _ => UniformValue::Float(a),
                };
                (def.name.as_str(), value)
            })
    }
}

/// A control's state at its default.
fn initial_state(def: &ControlDef) -> State {
    let mut output = def.default;
    match def.kind {
        ControlKind::Dropdown { .. } => output[0] = dropdown_value(def, def.default[0]),
        ControlKind::Bang(Bang::Plain | Bang::Smooth) => output = def.min,
        ControlKind::Bang(Bang::Counter | Bang::CounterSmooth) => output = [0.0; MAX_DIMENSIONS],
        ControlKind::Slider(Mode::Speed | Mode::Traveler)
        | ControlKind::Knob(Mode::Speed | Mode::Traveler)
        | ControlKind::Xy(Mode::Speed | Mode::Traveler) => {
            output = [0.0; MAX_DIMENSIONS];
        }
        ControlKind::Slider(Mode::Plain | Mode::Smooth)
        | ControlKind::Knob(Mode::Plain | Mode::Smooth)
        | ControlKind::Xy(Mode::Plain | Mode::Smooth)
        | ControlKind::Toggle { .. }
        | ControlKind::Color { .. } => {}
    }
    State {
        target: def.default,
        output,
        presses: 0,
        count: 0.0,
        rate: def.default,
        integral: [0.0; MAX_DIMENSIONS],
        glide: None,
    }
}

/// The value a dropdown index selects.
fn dropdown_value(def: &ControlDef, index: f32) -> f32 {
    let i = index.round().max(0.0) as usize;
    def.values.get(i).copied().unwrap_or(0.0)
}

/// The smoothing step for this frame: `PARAMS` per sixtieth of a second.
fn alpha(params: f32, dt: f32) -> f32 {
    1.0 - (1.0 - params.clamp(0.0, 1.0)).powf(dt * 60.0)
}

impl Aim {
    /// The operator's target, pushed by nothing.
    fn own(state: &State) -> Self {
        Self {
            target: state.target,
            rate: None,
        }
    }
}

/// What `slot`'s `push` makes of a control that is pushed on the way in: a
/// rate that is added up, an option, a press (D1221). Every other kind is
/// pushed on the way out, after its smoothing ([`Slot::settle`]).
fn aim(def: &ControlDef, state: &mut State, dt: f32, slot: &mut Slot, push: Push) -> Aim {
    let mut aim = Aim::own(state);
    match def.kind {
        ControlKind::Slider(Mode::Speed)
        | ControlKind::Knob(Mode::Speed)
        | ControlKind::Xy(Mode::Speed) => aim.target = slot.rate(def, &state.target, push),
        ControlKind::Slider(Mode::Traveler)
        | ControlKind::Knob(Mode::Traveler)
        | ControlKind::Xy(Mode::Traveler) => {
            // Its rate eases, so the push goes on the eased rate: put on
            // the target, a quick attack would be eased away.
            ease_rate(def, state, dt);
            aim.rate = Some(slot.rate(def, &state.rate, push));
        }
        ControlKind::Dropdown { .. } => {
            aim.target[0] = slot.option(def, state.target[0], push);
        }
        ControlKind::Bang(_) => {
            if slot.pressed(push) {
                state.presses = state.presses.saturating_add(1);
            }
        }
        ControlKind::Slider(Mode::Plain | Mode::Smooth)
        | ControlKind::Knob(Mode::Plain | Mode::Smooth)
        | ControlKind::Xy(Mode::Plain | Mode::Smooth)
        | ControlKind::Toggle { .. }
        | ControlKind::Color { .. } => {}
    }
    aim
}

/// Eases a `traveler`'s rate toward its target by one step.
fn ease_rate(def: &ControlDef, state: &mut State, dt: f32) {
    let a = alpha(def.params, dt);
    for i in 0..def.dims() {
        state.rate[i] += (state.target[i] - state.rate[i]) * a;
    }
}

/// Advances one control by `dt`, moved by a reaction when it has an `aim`.
///
/// Inlined into the loop with no reactions in it, which then costs what it
/// did before there were any (`examples/reactions-cost.rs`): left to itself
/// the compiler shares one copy and the loop takes two thirds longer.
#[inline(always)]
fn step(def: &ControlDef, state: &mut State, dt: f32, rate: f32, aim: Option<&Aim>) {
    let dims = def.dims();
    if let Some(seconds) = state.glide {
        // A macro's glide (D227): exponential, frame-rate independent, and
        // over once the output is within a ten-thousandth of the range.
        let a = 1.0 - (-dt / seconds).exp();
        let mut arrived = true;
        for i in 0..dims {
            state.output[i] += (state.target[i] - state.output[i]) * a;
            let span = (def.max[i] - def.min[i]).abs().max(f32::EPSILON);
            arrived &= (state.target[i] - state.output[i]).abs() <= span * 1e-4;
        }
        if arrived {
            state.output = state.target;
            state.glide = None;
        }
        return;
    }
    let a = alpha(def.params, dt);
    let ease = |output: &mut Values, target: &Values| {
        for i in 0..dims {
            output[i] += (target[i] - output[i]) * a;
        }
    };
    match def.kind {
        ControlKind::Slider(Mode::Plain)
        | ControlKind::Knob(Mode::Plain)
        | ControlKind::Xy(Mode::Plain)
        | ControlKind::Toggle { smooth: false }
        | ControlKind::Color { smooth: false } => state.output = state.target,
        ControlKind::Slider(Mode::Smooth)
        | ControlKind::Knob(Mode::Smooth)
        | ControlKind::Xy(Mode::Smooth)
        | ControlKind::Toggle { smooth: true }
        | ControlKind::Color { smooth: true } => ease(&mut state.output, &state.target),
        ControlKind::Slider(Mode::Speed)
        | ControlKind::Knob(Mode::Speed)
        | ControlKind::Xy(Mode::Speed) => {
            let target = aim.map_or(state.target, |aim| aim.target);
            for (i, target) in target.iter().enumerate().take(dims) {
                state.integral[i] += f64::from(*target) * f64::from(dt) * f64::from(rate);
                state.output[i] = state.integral[i] as f32;
            }
        }
        ControlKind::Slider(Mode::Traveler)
        | ControlKind::Knob(Mode::Traveler)
        | ControlKind::Xy(Mode::Traveler) => {
            let rate = match aim.and_then(|aim| aim.rate) {
                Some(rate) => rate,
                None => {
                    ease_rate(def, state, dt);
                    state.rate
                }
            };
            for (i, rate) in rate.iter().enumerate().take(dims) {
                state.integral[i] += f64::from(*rate) * f64::from(dt);
                state.output[i] = state.integral[i] as f32;
            }
        }
        ControlKind::Dropdown { smooth } => {
            let value = dropdown_value(def, aim.map_or(state.target[0], |aim| aim.target[0]));
            if smooth {
                state.output[0] += (value - state.output[0]) * a;
            } else {
                state.output[0] = value;
            }
        }
        ControlKind::Bang(Bang::Plain) => {
            state.output[0] = if state.presses > 0 {
                def.max[0]
            } else {
                def.min[0]
            };
            state.presses = 0;
        }
        ControlKind::Bang(Bang::Smooth) => {
            // The frame that takes a press shows the peak, and every frame
            // after falls by the smoothing step, as Synesthesia 1.25.4 draws
            // it (D702). The envelope runs in normalised units and is
            // mapped to the range on the way out, so an inverted range
            // still rises.
            let t = if state.presses > 0 {
                state.presses = 0;
                1.0
            } else {
                let t = def.normalize(0, state.output[0]);
                t - t * a
            };
            state.output[0] = def.denormalize(0, t);
        }
        ControlKind::Bang(Bang::Counter) => {
            state.count += state.presses as f32;
            state.presses = 0;
            state.output[0] = state.count;
        }
        ControlKind::Bang(Bang::CounterSmooth) => {
            state.count += state.presses as f32;
            state.presses = 0;
            state.output[0] += (state.count - state.output[0]) * a;
        }
    }
}

/// The components a write of `len` values touches: just `dimension` when
/// one is named (`None` when the control has no such component), else the
/// first `len`, at most every one the control has. A range, so a write
/// allocates nothing (D720).
fn write_slots(
    dims: usize,
    dimension: Option<usize>,
    len: usize,
) -> Option<std::ops::Range<usize>> {
    match dimension {
        Some(d) if d < dims => Some(d..d + 1),
        Some(_) => None,
        None => Some(0..dims.min(len)),
    }
}

/// `values`, normalised positions written from component `start`, in raw
/// units, with how many of them there are. No control has more than
/// [`MAX_DIMENSIONS`] components, so the rest are never read and a fixed
/// array holds all a write can use, without allocating (D720).
fn denormalized(def: &ControlDef, start: usize, values: &[f32]) -> (Values, usize) {
    let mut raw = [0.0; MAX_DIMENSIONS];
    let len = values.len().min(MAX_DIMENSIONS);
    for (offset, (out, t)) in raw.iter_mut().zip(values).enumerate() {
        let t = t.clamp(0.0, 1.0);
        *out = match def.kind {
            ControlKind::Dropdown { .. } => (t * def.max[0]).round(),
            ControlKind::Slider(_)
            | ControlKind::Knob(_)
            | ControlKind::Toggle { .. }
            | ControlKind::Bang(_)
            | ControlKind::Xy(_)
            | ControlKind::Color { .. } => def.denormalize(start + offset, t),
        };
    }
    (raw, len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::RawControl;
    use anyhow::Result;

    fn bank(controls: &[&str]) -> Result<ControlBank> {
        let mut defs = Vec::new();
        for json in controls {
            let raw: RawControl = serde_json::from_str(json)?;
            defs.push(ControlDef::from_raw(&raw)?);
        }
        Ok(ControlBank::new(defs)?)
    }

    #[test]
    fn a_write_works_in_a_range_and_a_fixed_array() -> Result<()> {
        // The types are the proof (D720): were either helper to build a
        // `Vec` again, these annotations would stop the test compiling.
        let slots: Option<std::ops::Range<usize>> = write_slots(3, None, 5);
        assert_eq!(slots, Some(0..3), "never past the control's components");
        assert_eq!(
            write_slots(2, Some(1), 4),
            Some(1..2),
            "one named component"
        );
        assert_eq!(write_slots(2, Some(2), 1), None, "no such component");
        let raw: RawControl = serde_json::from_str(
            r#"{ "NAME": "p", "TYPE": "xy", "MIN": [0, -1], "MAX": [10, 1] }"#,
        )?;
        let def = ControlDef::from_raw(&raw)?;
        let (values, len): ([f32; MAX_DIMENSIONS], usize) =
            denormalized(&def, 0, &[0.5, 2.0, 0.1, 0.9]);
        assert_eq!(
            len, MAX_DIMENSIONS,
            "at most every component a control can have"
        );
        assert_eq!((values[0], values[1]), (5.0, 1.0), "raw units, clamped");
        Ok(())
    }

    #[test]
    fn normalised_writes_land_as_before() -> Result<()> {
        let mut controls = bank(&[
            r#"{ "NAME": "p", "TYPE": "xy", "MIN": [0, -1], "MAX": [10, 1] }"#,
            r#"{ "NAME": "m", "TYPE": "dropdown", "VALUES": [3, 4, 5] }"#,
        ])?;
        controls.set_normalized(0, None, &[0.25, 1.0, 0.5]);
        assert_eq!(
            controls.target(0).map(|t| [t[0], t[1]]),
            Some([2.5, 1.0]),
            "both"
        );
        controls.set_normalized(0, Some(1), &[0.0]);
        assert_eq!(
            controls.target(0).map(|t| [t[0], t[1]]),
            Some([2.5, -1.0]),
            "one"
        );
        controls.set_normalized(0, Some(2), &[0.5]);
        assert_eq!(
            controls.target(0).map(|t| [t[0], t[1]]),
            Some([2.5, -1.0]),
            "no z"
        );
        controls.set_normalized(1, None, &[0.6]);
        assert_eq!(
            controls.target(1).map(|t| t[0]),
            Some(1.0),
            "dropdown index"
        );
        Ok(())
    }

    fn out(bank: &ControlBank, index: usize) -> f32 {
        bank.output(index).map_or(f32::NAN, |values| values[0])
    }

    #[test]
    fn smoothing_takes_the_same_wall_time_at_any_frame_rate() -> Result<()> {
        let json = r#"{ "NAME": "s", "TYPE": "slider smooth", "PARAMS": 0.1 }"#;
        let mut fast = bank(&[json])?;
        let mut slow = bank(&[json])?;
        fast.set(0, None, &[1.0]);
        slow.set(0, None, &[1.0]);
        for _ in 0..60 {
            fast.tick(1.0 / 60.0);
        }
        for _ in 0..30 {
            slow.tick(1.0 / 30.0);
        }
        assert!(
            (out(&fast, 0) - out(&slow, 0)).abs() < 1e-4,
            "one second at 60 fps ({}) and at 30 fps ({}) should agree",
            out(&fast, 0),
            out(&slow, 0)
        );
        Ok(())
    }

    #[test]
    fn at_sixty_fps_one_frame_steps_by_params() -> Result<()> {
        let mut b = bank(&[r#"{ "NAME": "s", "TYPE": "slider smooth", "PARAMS": 0.1 }"#])?;
        b.set(0, None, &[1.0]);
        b.tick(1.0 / 60.0);
        assert!((out(&b, 0) - 0.1).abs() < 1e-5, "got {}", out(&b, 0));
        Ok(())
    }

    #[test]
    fn speed_integrates_the_target_per_second() -> Result<()> {
        let mut b = bank(&[r#"{ "NAME": "s", "TYPE": "slider speed", "MIN": -2, "MAX": 2 }"#])?;
        b.set(0, None, &[2.0]);
        for _ in 0..30 {
            b.tick(1.0 / 60.0);
        }
        assert!(
            (out(&b, 0) - 1.0).abs() < 1e-4,
            "half a second at 2/s, got {}",
            out(&b, 0)
        );
        Ok(())
    }

    /// The spacing of `f32` values just above `x` (for `x >= 0`).
    fn ulp(x: f32) -> f32 {
        f32::from_bits(x.to_bits() + 1) - x
    }

    #[test]
    fn a_speed_control_keeps_its_pace_four_hours_in() -> Result<()> {
        // D390: summed in f32, 4 h at 2/s and 60 fps ended at 28710.04
        // instead of 28800, each frame's step 0.033203 instead of 0.033333.
        const FRAMES: u32 = 4 * 3600 * 60;
        let dt = 1.0_f32 / 60.0;
        let mut b = bank(&[r#"{ "NAME": "s", "TYPE": "slider speed", "MIN": 0, "MAX": 2 }"#])?;
        b.set(0, None, &[2.0]);
        for _ in 0..FRAMES {
            b.tick(dt);
        }
        let exact = |frames: u32| f64::from(frames) * 2.0 * f64::from(dt);
        let at = out(&b, 0);
        let error = (f64::from(at) - exact(FRAMES)).abs();
        assert!(
            error <= f64::from(ulp(at)) / 2.0,
            "4 h in: {at}, exact {}, error {error} beyond half an f32 step",
            exact(FRAMES)
        );
        b.tick(dt);
        let step = out(&b, 0) - at;
        let true_step = (exact(FRAMES + 1) - exact(FRAMES)) as f32;
        assert!(
            (step - true_step).abs() <= ulp(at),
            "a frame's step 4 h in is {step}, not {true_step} to one f32 step"
        );
        Ok(())
    }

    #[test]
    fn a_control_slowed_after_hours_at_speed_still_moves() -> Result<()> {
        // D390: summed in f32, 3 h at 10/s reached about 1.1e5, where a
        // step of 0.1/60 is under half the f32 spacing: the output froze.
        let dt = 1.0_f32 / 60.0;
        let mut b = bank(&[
            r#"{ "NAME": "s", "TYPE": "slider speed", "MIN": 0, "MAX": 10 }"#,
            r#"{ "NAME": "t", "TYPE": "slider traveler", "MIN": 0, "MAX": 10, "PARAMS": 1.0 }"#,
        ])?;
        b.set(0, None, &[10.0]);
        b.set(1, None, &[10.0]);
        for _ in 0..3 * 3600 * 60 {
            b.tick(dt);
        }
        let before = [out(&b, 0), out(&b, 1)];
        b.set(0, None, &[0.1]);
        b.set(1, None, &[0.1]);
        for _ in 0..60 * 60 {
            b.tick(dt);
        }
        for (index, start) in before.into_iter().enumerate() {
            let moved = out(&b, index) - start;
            assert!(
                (moved - 6.0).abs() < 0.05,
                "control {index} from {start}: a minute at 0.1/s moved {moved}, not 6"
            );
        }
        Ok(())
    }

    #[test]
    fn a_rate_scales_speed_controls_and_nothing_else() -> Result<()> {
        let mut b = bank(&[
            r#"{ "NAME": "s", "TYPE": "slider speed", "MIN": -2, "MAX": 2 }"#,
            r#"{ "NAME": "m", "TYPE": "slider smooth", "MIN": 0, "MAX": 1 }"#,
        ])?;
        b.set(0, None, &[2.0]);
        b.set(1, None, &[1.0]);
        let mut plain = b.clone();
        for _ in 0..30 {
            b.tick_at(1.0 / 60.0, 1.5);
            plain.tick(1.0 / 60.0);
        }
        assert!(
            (out(&b, 0) - 1.5).abs() < 1e-4,
            "half a second at 2/s and rate 1.5, got {}",
            out(&b, 0)
        );
        assert!(
            (out(&b, 1) - out(&plain, 1)).abs() < 1e-6,
            "smoothing stays on real time"
        );
        let mut odd = b.clone();
        let before = out(&odd, 0);
        odd.tick_at(1.0 / 60.0, -3.0);
        assert!(
            (out(&odd, 0) - before).abs() < 1e-6,
            "a negative rate holds still"
        );
        odd.tick_at(1.0 / 60.0, f32::NAN);
        assert!(
            (out(&odd, 0) - before - 2.0 / 60.0).abs() < 1e-4,
            "a rate that is not a number counts as 1"
        );
        Ok(())
    }

    #[test]
    fn a_traveler_accelerates_toward_its_speed_and_integrates_it() -> Result<()> {
        // D197: `slider traveler` is a speed whose rate eases with PARAMS.
        let mut b = bank(&[
            r#"{ "NAME": "t", "TYPE": "slider traveler", "MIN": -2, "MAX": 2, "DEFAULT": 0, "PARAMS": 0.1 }"#,
        ])?;
        b.set(0, None, &[2.0]);
        b.tick(1.0 / 60.0);
        let first = out(&b, 0);
        assert!(
            first > 0.0 && first < 2.0 / 60.0,
            "the first frame moves, but slower than full speed: {first}"
        );
        for _ in 0..600 {
            b.tick(1.0 / 60.0);
        }
        let before = out(&b, 0);
        b.tick(1.0 / 60.0);
        let step = out(&b, 0) - before;
        assert!(
            (step - 2.0 / 60.0).abs() < 1e-3,
            "after ten seconds it travels at the full 2/s: {step}"
        );
        assert!(
            ControlKind::parse("t", "toggle traveler").is_err(),
            "only sliders, knobs and xy pads travel"
        );
        Ok(())
    }

    #[test]
    fn a_bang_is_max_for_exactly_one_frame() -> Result<()> {
        let mut b = bank(&[r#"{ "NAME": "b", "TYPE": "bang" }"#])?;
        b.press(0);
        b.tick(1.0 / 60.0);
        assert_eq!(out(&b, 0), 1.0, "the frame after the press");
        b.tick(1.0 / 60.0);
        assert_eq!(out(&b, 0), 0.0, "and back the frame after");
        Ok(())
    }

    #[test]
    fn counter_presses_between_frames_are_not_lost() -> Result<()> {
        let mut b = bank(&[r#"{ "NAME": "c", "TYPE": "bang counter" }"#])?;
        b.press(0);
        b.press(0);
        b.press(0);
        b.tick(1.0 / 60.0);
        assert_eq!(out(&b, 0), 3.0, "three presses in one frame count three");
        Ok(())
    }

    #[test]
    fn a_smooth_bang_rises_then_falls() -> Result<()> {
        let mut b = bank(&[r#"{ "NAME": "b", "TYPE": "bang smooth", "PARAMS": 0.2 }"#])?;
        b.press(0);
        let mut peak = 0.0_f32;
        for _ in 0..30 {
            b.tick(1.0 / 60.0);
            peak = peak.max(out(&b, 0));
        }
        assert!(
            peak > 0.95,
            "the envelope should reach its peak, got {peak}"
        );
        assert!(out(&b, 0) < 0.1, "and decay afterwards, got {}", out(&b, 0));
        Ok(())
    }

    #[test]
    fn a_toggle_snaps_to_its_ends_even_when_inverted() -> Result<()> {
        let mut b =
            bank(&[r#"{ "NAME": "t", "TYPE": "toggle", "MIN": 1, "MAX": 0, "DEFAULT": 1 }"#])?;
        b.tick(0.0);
        assert_eq!(out(&b, 0), 1.0, "default is MIN, i.e. off");
        b.press(0);
        b.tick(0.0);
        assert_eq!(out(&b, 0), 0.0, "pressed: MAX");
        Ok(())
    }

    #[test]
    fn a_dropdown_outputs_the_selected_value() -> Result<()> {
        let mut b = bank(&[
            r#"{ "NAME": "d", "TYPE": "dropdown", "LABELS": ["a","b","c"], "VALUES": [0.5, 2, 7] }"#,
        ])?;
        b.tick(0.0);
        assert_eq!(out(&b, 0), 0.5, "index 0 by default");
        b.set_normalized(0, None, &[1.0]);
        b.tick(0.0);
        assert_eq!(out(&b, 0), 7.0, "normalised 1 is the last option");
        Ok(())
    }

    #[test]
    fn names_resolve_by_the_script_api_rule() -> Result<()> {
        let b = bank(&[r#"{ "NAME": "rate_in", "TYPE": "slider" }"#])?;
        assert_eq!(b.find("Rate In"), Some(0), "spacing and case are ignored");
        assert_eq!(b.find("rate_out"), None, "a different name");
        Ok(())
    }

    #[test]
    fn names_equal_once_normalised_load_and_the_exact_name_wins() -> Result<()> {
        // D196: a real scene has `in_or_out` and `inOrOut`.
        let b = bank(&[
            r#"{ "NAME": "rate_in", "TYPE": "slider" }"#,
            r#"{ "NAME": "rateIn", "TYPE": "slider" }"#,
        ])?;
        assert_eq!(b.find("rate_in"), Some(0), "exact first");
        assert_eq!(b.find("rateIn"), Some(1), "exact second");
        assert_eq!(b.find("RATE IN"), Some(0), "normalised reaches the first");
        let duplicate = bank(&[
            r#"{ "NAME": "x", "TYPE": "slider" }"#,
            r#"{ "NAME": "x", "TYPE": "slider" }"#,
        ]);
        assert!(duplicate.is_err(), "an exact duplicate is still an error");
        Ok(())
    }

    #[test]
    fn a_partial_write_touches_one_dimension() -> Result<()> {
        let mut b = bank(&[
            r#"{ "NAME": "p", "TYPE": "xy", "MIN": -1, "MAX": 1, "DEFAULT": [0.5, 0.5] }"#,
        ])?;
        b.set(0, Some(1), &[-1.0]);
        b.tick(0.0);
        assert_eq!(
            b.output(0).map(|v| (v[0], v[1])),
            Some((0.5, -1.0)),
            "only y changed"
        );
        Ok(())
    }

    #[test]
    fn set_default_eases_home_without_jumping() -> Result<()> {
        let mut b =
            bank(&[r#"{ "NAME": "s", "TYPE": "slider smooth", "PARAMS": 0.5, "DEFAULT": 0.25 }"#])?;
        b.set(0, None, &[1.0]);
        b.tick(1.0 / 60.0);
        b.set_default(0);
        assert_eq!(
            b.target(0).map(|v| v[0]),
            Some(0.25),
            "the target is the default again"
        );
        assert!(
            out(&b, 0) > 0.5,
            "but the output has not jumped: {}",
            out(&b, 0)
        );
        Ok(())
    }

    #[test]
    fn set_default_leaves_a_bang_alone() -> Result<()> {
        let mut b = bank(&[r#"{ "NAME": "b", "TYPE": "bang" }"#])?;
        b.set_default(0);
        b.tick(1.0 / 60.0);
        assert_eq!(
            out(&b, 0),
            0.0,
            "returning a bang to default is not a press"
        );
        Ok(())
    }

    #[test]
    fn randomize_draws_one_position_per_component() -> Result<()> {
        let mut b = bank(&[
            r#"{ "NAME": "p", "TYPE": "xy", "MIN": 0, "MAX": 10 }"#,
            r#"{ "NAME": "d", "TYPE": "dropdown", "LABELS": ["a","b","c"], "VALUES": [5, 6, 7] }"#,
        ])?;
        let mut draws = [0.25_f32, 0.75].into_iter();
        b.randomize(0, || draws.next().unwrap_or(0.0));
        b.tick(0.0);
        assert_eq!(
            b.output(0).map(|v| (v[0], v[1])),
            Some((2.5, 7.5)),
            "x then y, mapped across the range"
        );
        b.randomize(1, || 1.0);
        b.tick(0.0);
        assert_eq!(out(&b, 1), 7.0, "a dropdown picks an option, here the last");
        Ok(())
    }

    #[test]
    fn randomize_leaves_a_bang_alone() -> Result<()> {
        let mut b = bank(&[r#"{ "NAME": "b", "TYPE": "bang" }"#])?;
        b.randomize(0, || 1.0);
        b.tick(1.0 / 60.0);
        assert_eq!(out(&b, 0), 0.0, "a random press is not a value");
        Ok(())
    }

    #[test]
    fn a_glide_eases_a_plain_slider_and_any_other_write_ends_it() -> Result<()> {
        let mut b = bank(&[
            r#"{ "NAME": "s", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.0 }"#,
        ])?;
        b.set_normalized_gliding(0, None, &[1.0], 0.5);
        b.tick(0.5);
        let out = b.output(0).map_or(f32::NAN, |v| v[0]);
        assert!(
            (out - (1.0 - (-1.0_f32).exp())).abs() < 1e-4,
            "one time constant in: {out}"
        );
        for _ in 0..600 {
            b.tick(1.0 / 60.0);
        }
        assert_eq!(b.output(0).map(|v| v[0]), Some(1.0), "it arrives");
        b.set_normalized_gliding(0, None, &[0.0], 2.0);
        b.tick(0.1);
        b.set(0, None, &[0.25]);
        b.tick(1.0 / 60.0);
        assert_eq!(
            b.output(0).map(|v| v[0]),
            Some(0.25),
            "a plain write snaps again: the glide is over"
        );
        Ok(())
    }

    #[test]
    fn a_dropdown_write_that_is_not_a_number_selects_the_first_option() -> Result<()> {
        // A slider clamps NaN to its low end; a dropdown kept NaN as its
        // target, which the UI showed and a preset saved as `null`.
        let mut b = bank(&[
            r#"{ "NAME": "d", "TYPE": "dropdown", "LABELS": ["a","b","c"], "VALUES": [5, 6, 7], "DEFAULT": 2 }"#,
        ])?;
        b.set(0, None, &[f32::NAN]);
        assert_eq!(
            b.target(0).map(|v| v[0]),
            Some(0.0),
            "NaN selects the first option"
        );
        b.set(0, None, &[2.0]);
        b.set_normalized(0, None, &[f32::NAN]);
        assert_eq!(b.target(0).map(|v| v[0]), Some(0.0), "a normalised NaN too");
        b.tick(0.0);
        assert_eq!(out(&b, 0), 5.0, "and the shader sees its value");
        Ok(())
    }

    #[test]
    fn a_smooth_bang_peaks_on_the_pressed_frame_and_decays_as_synesthesia_does() -> Result<()> {
        // Measured on the T480 (D702): a press shows 1.0 on the next frame,
        // then PARAMS 0.3 reads 0.70, 0.48, 0.34, 0.24 a sixtieth apart.
        let mut b = bank(&[r#"{ "NAME": "b", "TYPE": "bang smooth", "PARAMS": 0.3 }"#])?;
        b.press(0);
        b.tick(1.0 / 60.0);
        assert_eq!(out(&b, 0), 1.0, "the pressed frame is the peak");
        for (frame, measured) in [0.702_f32, 0.482, 0.341, 0.239].iter().enumerate() {
            b.tick(1.0 / 60.0);
            assert!(
                (out(&b, 0) - measured).abs() < 0.015,
                "frame {} after the peak: {} against Synesthesia's {measured}",
                frame + 1,
                out(&b, 0)
            );
        }
        let mut paused = bank(&[r#"{ "NAME": "b", "TYPE": "bang smooth" }"#])?;
        paused.press(0);
        paused.tick(0.0);
        assert_eq!(out(&paused, 0), 1.0, "a paused frame still shows the press");
        paused.tick(0.0);
        assert_eq!(out(&paused, 0), 1.0, "and holds it while no time passes");
        Ok(())
    }
}

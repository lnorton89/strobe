// ============================================================================
// Module:       strobe_app::show::moves
// Description:  Records the operator's control moves into the cue that is
//               playing, and replays a cue's recorded moves.
//
// Dependencies: strobe-playlist (CueMoves), strobe-scene (ControlBank);
//               crate::session (Targets)
// ============================================================================

//! Recorded control moves, live (D1300).
//!
//! [`Moves`] sits between the operator and the live scene's two control
//! banks. The show calls it at fixed places in its frame:
//!
//! 1. [`Moves::observe`] first, before the clock moves. A control that is not
//!    where the last frame left it was moved from outside the show: by the
//!    mouse, MIDI, OSC, the remote, a preset or an undo. Nobody has to tell
//!    this module who; the scene's script and the replay write inside the
//!    frame and are already counted (D1304).
//! 2. [`Moves::play`] once the clock is where this frame is, before the scene
//!    advances.
//! 3. [`Moves::settle`] after it has, which notes where everything is.
//!
//! A control the operator moves is theirs until the cue ends: its lane stops
//! (D1305). What is recorded and replayed is always the *target*, where the
//! operator has the control, so a reaction goes on pushing round it
//! (D1306).
//!
//! Nothing here allocates while a cue plays. Lanes are matched to the
//! scene's controls when the cue begins, and only a recording grows.

use crate::session::Targets;
use std::sync::Arc;
use strobe_playlist::moves::{Shape, Thinner, whole_bars, whole_hundredths};
use strobe_playlist::{Bank, CueMoves, Lane, TimeBase};
use strobe_scene::control::def::{ControlDef, MAX_DIMENSIONS, Values};
use strobe_scene::control::kind::ControlKind;
use strobe_scene::control::runtime::ControlBank;

/// The most presses of one button a frame replays: after a stall, a button
/// tapped through it is not hammered.
const MAX_PRESSES: u64 = 4;

/// The live scene's controls and the output's.
pub type Banks<'a> = [&'a ControlBank; 2];

/// [`Banks`], to write.
pub type BanksMut<'a> = [&'a mut ControlBank; 2];

/// Where in the cue playback is, both ways of counting.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Position {
    /// Seconds since it started.
    pub seconds: f64,
    /// Beats since it started.
    pub beats: f64,
}

impl Position {
    fn of(self, base: TimeBase) -> f64 {
        match base {
            TimeBase::Seconds => self.seconds,
            TimeBase::Beats => self.beats,
        }
    }
}

/// What is known of one bank's controls, by index.
#[derive(Debug, Default)]
struct Side {
    /// Whose controls these are; another handle is another scene's, or the
    /// same one loaded again.
    defs: Option<Arc<[ControlDef]>>,
    /// Where each control was when the cue began.
    base: Vec<Values>,
    /// Where each was at the end of the last frame.
    seen: Vec<Values>,
    /// Presses each had waiting then.
    presses: Vec<u32>,
    /// The operator has moved it since the cue began.
    touched: Vec<bool>,
}

impl Side {
    fn knows(&self, bank: &ControlBank) -> bool {
        self.defs
            .as_ref()
            .is_some_and(|defs| std::ptr::eq(defs.as_ref(), bank.defs()))
    }

    /// Notes where every control is.
    fn settle(&mut self, bank: &ControlBank) {
        for (index, (seen, presses)) in self.seen.iter_mut().zip(&mut self.presses).enumerate() {
            if let Some(target) = bank.target(index) {
                *seen = *target;
            }
            *presses = bank.presses(index);
        }
    }

    /// Starts over with `bank` as it is now.
    fn begin(&mut self, bank: &ControlBank) {
        let count = bank.defs().len();
        self.defs = Some(bank.shared_defs());
        self.seen.clear();
        self.seen.resize(count, [0.0; MAX_DIMENSIONS]);
        self.presses.clear();
        self.presses.resize(count, 0);
        self.settle(bank);
        self.base.clone_from(&self.seen);
        self.touched.clear();
        self.touched.resize(count, false);
    }

    /// Takes the same controls in another bank (the scene was loaded again),
    /// keeping by name what is known of them.
    fn adopt(&mut self, bank: &ControlBank) {
        let old = std::mem::take(self);
        self.begin(bank);
        for (index, def) in old.defs.iter().flat_map(|defs| defs.iter()).enumerate() {
            let Some(now) = bank.find(&def.name) else {
                continue;
            };
            if let (Some(to), Some(from)) = (self.base.get_mut(now), old.base.get(index)) {
                *to = *from;
            }
            if let (Some(to), Some(from)) = (self.touched.get_mut(now), old.touched.get(index)) {
                *to = *from;
            }
        }
    }

    fn is_touched(&self, index: usize) -> bool {
        self.touched.get(index).copied().unwrap_or(false)
    }
}

/// One lane, matched to a control of the live scene.
#[derive(Debug)]
struct Playing {
    bank: Bank,
    index: usize,
    /// The control has nothing between two values.
    stepped: bool,
    lane: Lane,
    /// What was last written, so a control is written when its value changes
    /// and not every frame. `None` while the cue's own value stands.
    sent: Option<Values>,
    /// Points passed so far, for a button.
    pressed: u64,
}

/// A recording under way.
#[derive(Debug)]
struct Recording {
    section: usize,
    cue: usize,
    base: TimeBase,
    /// By control index; a control nobody has moved has none.
    scene: Vec<Option<Thinner>>,
    output: Vec<Option<Thinner>>,
}

/// A recording that has ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Recorded {
    /// The authored section of the cue it was made on.
    pub section: usize,
    /// The authored cue inside it.
    pub cue: usize,
    /// What was recorded; empty when nothing was moved.
    pub moves: CueMoves,
}

/// The live cue's moves, played and recorded. See the module docs.
#[derive(Debug, Default)]
pub struct Moves {
    scene: Side,
    output: Side,
    /// The live cue's, as the playlist has it.
    moves: CueMoves,
    lanes: Vec<Playing>,
    /// Controls whose lane was cleared while it moved them: the cue's own
    /// value goes back on them.
    loose: Vec<(Bank, usize)>,
    /// [`Self::lanes`] have to be matched again.
    stale: bool,
    /// Where the last observed frame was.
    at: Position,
    recording: Option<Recording>,
}

/// How many numbers a control's points have.
fn width(def: &ControlDef) -> usize {
    match def.kind {
        ControlKind::Bang(_) => 0,
        ControlKind::Slider(_)
        | ControlKind::Knob(_)
        | ControlKind::Xy(_)
        | ControlKind::Color { .. }
        | ControlKind::Toggle { .. }
        | ControlKind::Dropdown { .. } => def.dims(),
    }
}

/// How a control's moves are thinned and replayed.
fn shape(def: &ControlDef) -> Shape {
    match def.kind {
        ControlKind::Bang(_) => Shape::Presses,
        ControlKind::Toggle { .. } | ControlKind::Dropdown { .. } => Shape::Steps,
        ControlKind::Slider(_)
        | ControlKind::Knob(_)
        | ControlKind::Xy(_)
        | ControlKind::Color { .. } => {
            let mut range = [0.0; MAX_DIMENSIONS];
            for (slot, range) in range.iter_mut().enumerate().take(def.dims()) {
                *range = def.max[slot] - def.min[slot];
            }
            Shape::Line(range)
        }
    }
}

impl Moves {
    /// The cue now playing in `banks` has just been given its settings, at
    /// `began`; it replays `moves`. A press before a cue resumed part way is
    /// in the past and is not played.
    pub fn begin(&mut self, banks: Banks<'_>, moves: Option<&CueMoves>, began: Position) {
        self.scene.begin(banks[0]);
        self.output.begin(banks[1]);
        self.lanes.clear();
        self.loose.clear();
        self.at = began;
        self.set(moves);
        self.bind(banks);
    }

    /// The live cue plays on, `at` into it, in an edited playlist.
    pub fn carry_on(&mut self, banks: Banks<'_>, moves: Option<&CueMoves>, at: Position) {
        self.at = at;
        self.set(moves);
        self.bind(banks);
    }

    /// The live cue has other moves from here on: they were recorded or
    /// edited. What the operator took stays theirs.
    pub fn set(&mut self, moves: Option<&CueMoves>) {
        self.moves = moves.cloned().unwrap_or_default();
        self.stale = true;
    }

    /// Matches the lanes to the scene's controls, by the rule scripts and
    /// presets find them by. One the scene does not have is left out.
    fn bind(&mut self, banks: Banks<'_>) {
        self.stale = false;
        let before = std::mem::take(&mut self.lanes);
        for (which, bank) in [(Bank::Scene, banks[0]), (Bank::Output, banks[1])] {
            for (name, lane) in self.moves.bank(which) {
                let found = bank
                    .find(name)
                    .and_then(|index| Some((index, bank.defs().get(index)?)));
                let Some((index, def)) = found else {
                    log::warn!("playlist: recorded moves of `{name}`, which this scene has not");
                    continue;
                };
                if lane.values != width(def) || !bank.can_react(index) {
                    log::warn!("playlist: the recorded moves of `{name}` do not fit it");
                    continue;
                }
                let at = self.at.of(self.moves.base);
                self.lanes.push(Playing {
                    bank: which,
                    index,
                    stepped: matches!(shape(def), Shape::Steps),
                    lane: lane.clone(),
                    sent: before
                        .iter()
                        .find(|old| old.bank == which && old.index == index)
                        .and_then(|old| old.sent),
                    pressed: if at > 0.0 {
                        self.moves.passed(lane, at)
                    } else {
                        0
                    },
                });
            }
        }
        for old in before.iter().filter(|old| old.sent.is_some()) {
            let kept = |new: &Playing| new.bank == old.bank && new.index == old.index;
            if !self.lanes.iter().any(kept) {
                self.loose.push((old.bank, old.index));
            }
        }
    }

    /// Finds what the operator moved since the last frame, which ended at
    /// `at`, and records it if a recording is on.
    pub fn observe(&mut self, banks: Banks<'_>, at: Position) {
        if !self.scene.knows(banks[0]) {
            self.scene.adopt(banks[0]);
            self.stale = true;
            // Its lanes were for controls by another index.
            if let Some(recording) = self.recording.as_mut() {
                recording.scene.clear();
                recording.scene.resize_with(self.scene.seen.len(), || None);
            }
        }
        if !self.output.knows(banks[1]) {
            self.output.adopt(banks[1]);
            self.stale = true;
        }
        if self.stale {
            self.bind(banks);
        }
        let before = self.at;
        self.at = at;
        let Self {
            scene,
            output,
            recording,
            ..
        } = self;
        let mut recording = recording.as_mut();
        for (which, side, bank) in [
            (Bank::Scene, scene, banks[0]),
            (Bank::Output, output, banks[1]),
        ] {
            for (index, def) in bank.defs().iter().enumerate() {
                let (Some(was), Some(now)) = (side.seen.get(index), bank.target(index)) else {
                    continue;
                };
                let had = side.presses.get(index).copied().unwrap_or(0);
                let pressed = bank.presses(index).saturating_sub(had);
                if pressed == 0 && was == now {
                    continue;
                }
                if let Some(touched) = side.touched.get_mut(index) {
                    *touched = true;
                }
                // The master is the operator's fader alone, in a recording as
                // for a reaction (D1222, D1308).
                if let Some(recording) = recording.as_deref_mut()
                    && bank.can_react(index)
                {
                    recording.take(which, index, def, [(before, was), (at, now)]);
                }
            }
        }
    }

    /// Writes where the recording has each control at `at`, except those the
    /// operator took.
    pub fn play(&mut self, banks: BanksMut<'_>, at: Position) {
        for (which, index) in self.loose.drain(..) {
            let (side, bank) = match which {
                Bank::Scene => (&self.scene, &mut *banks[0]),
                Bank::Output => (&self.output, &mut *banks[1]),
            };
            if !side.is_touched(index)
                && let Some(base) = side.base.get(index)
            {
                bank.set(index, None, base);
            }
        }
        if self.lanes.is_empty() {
            return;
        }
        let position = at.of(self.moves.base);
        let (_, phase) = self.moves.phase(position);
        for playing in &mut self.lanes {
            let (side, bank) = match playing.bank {
                Bank::Scene => (&self.scene, &mut *banks[0]),
                Bank::Output => (&self.output, &mut *banks[1]),
            };
            let index = playing.index;
            let taken = side.is_touched(index);
            if playing.lane.values == 0 {
                let passed = self.moves.passed(&playing.lane, position);
                let due = passed.saturating_sub(playing.pressed);
                playing.pressed = passed;
                if !taken {
                    for _ in 0..due.min(MAX_PRESSES) {
                        bank.press(index);
                    }
                }
                continue;
            }
            if taken {
                continue;
            }
            let wanted = playing.lane.at(phase, playing.stepped);
            if wanted == playing.sent {
                continue;
            }
            // Back before the first point (a loop's next time round), the
            // control is the cue's own again.
            if let Some(value) = wanted.or_else(|| side.base.get(index).copied()) {
                bank.set(index, None, &value);
            }
            playing.sent = wanted;
        }
    }

    /// Notes where every control is at the end of the frame: from here on
    /// what moves one is the operator.
    pub fn settle(&mut self, banks: Banks<'_>) {
        self.scene.settle(banks[0]);
        self.output.settle(banks[1]);
    }

    /// `meta` with every output control the replay moved back where it was
    /// when the cue began, for the next cue to carry over; `None` when it
    /// moved none (D1307). Copies the bank, once a cue at most.
    pub fn given_back(&self, meta: &ControlBank) -> Option<ControlBank> {
        let mut moved = self.replayed(Bank::Output).peekable();
        moved.peek()?;
        let mut back = meta.clone();
        for index in moved {
            if let Some(base) = self.output.base.get(index) {
                back.set(index, None, base);
            }
        }
        Some(back)
    }

    /// The controls of one bank the replay has now where it wants them.
    fn replayed(&self, bank: Bank) -> impl Iterator<Item = usize> {
        self.lanes
            .iter()
            .filter(move |playing| playing.bank == bank && playing.sent.is_some())
            .map(|playing| playing.index)
            .filter(move |index| !self.side(bank).is_touched(*index))
    }

    fn side(&self, bank: Bank) -> &Side {
        match bank {
            Bank::Scene => &self.scene,
            Bank::Output => &self.output,
        }
    }

    /// Makes `targets`, the live scene's, what the operator has: a control
    /// the replay is moving counts as where it was when the cue began, and
    /// the lanes the operator took are named, so a restart gives them
    /// neither (D1307).
    pub fn operators(&self, targets: &mut Targets) {
        for (bank, list) in [
            (Bank::Scene, &mut targets.scene),
            (Bank::Output, &mut targets.meta),
        ] {
            let side = self.side(bank);
            for index in self.replayed(bank) {
                if let Some((_, value)) = list.iter_mut().find(|(at, _)| *at == index)
                    && let Some(base) = side.base.get(index)
                {
                    *value = *base;
                }
            }
        }
        targets.taken = self.taken(Bank::Scene);
        targets.meta_taken = self.taken(Bank::Output);
    }

    fn taken(&self, bank: Bank) -> Vec<usize> {
        self.lanes
            .iter()
            .filter(|playing| playing.bank == bank)
            .map(|playing| playing.index)
            .filter(|index| self.side(bank).is_touched(*index))
            .collect()
    }

    /// `targets`, saved through [`Self::operators`], were just put into
    /// `banks`: nobody moved anything, and the lanes the operator had
    /// taken are theirs again.
    pub fn restored(&mut self, banks: Banks<'_>, targets: &Targets) {
        self.scene.begin(banks[0]);
        self.output.begin(banks[1]);
        for (side, taken) in [
            (&mut self.scene, &targets.taken),
            (&mut self.output, &targets.meta_taken),
        ] {
            for index in taken {
                if let Some(touched) = side.touched.get_mut(*index) {
                    *touched = true;
                }
            }
        }
        for playing in &mut self.lanes {
            playing.sent = None;
        }
    }

    /// Whether the operator has moved the control `name` since the cue
    /// began, so that its lane is stopped.
    pub fn is_taken(&self, bank: Bank, name: &str) -> bool {
        let side = self.side(bank);
        side.defs
            .iter()
            .flat_map(|defs| defs.iter())
            .position(|def| def.name == name)
            .is_some_and(|index| side.is_touched(index))
    }

    // ---- recording ---------------------------------------------------------

    /// Records from here on into the cue authored at `section` and `cue`.
    /// `on_the_beat` says the cue is counted in beats and the music's tempo
    /// is to be trusted; a cue that has moves already keeps their time base,
    /// so its lanes stay together (D1301).
    pub fn record(&mut self, section: usize, cue: usize, on_the_beat: bool) {
        let base = if self.moves.is_empty() {
            if on_the_beat {
                TimeBase::Beats
            } else {
                TimeBase::Seconds
            }
        } else {
            self.moves.base
        };
        self.recording = Some(Recording {
            section,
            cue,
            base,
            scene: vec_of_none(self.scene.seen.len()),
            output: vec_of_none(self.output.seen.len()),
        });
    }

    /// Whether a recording is on.
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// The authored cue being recorded, and how many controls so far.
    pub fn recording(&self) -> Option<(usize, usize, usize)> {
        self.recording.as_ref().map(|recording| {
            let moved = |lanes: &[Option<Thinner>]| lanes.iter().flatten().count();
            (
                recording.section,
                recording.cue,
                moved(&recording.scene) + moved(&recording.output),
            )
        })
    }

    /// Ends the recording and gives what it got.
    pub fn finish(&mut self) -> Option<Recorded> {
        let recording = self.recording.take()?;
        let at = self.at.of(recording.base);
        let mut moves = CueMoves {
            base: recording.base,
            length: match recording.base {
                TimeBase::Beats => whole_bars(at),
                TimeBase::Seconds => whole_hundredths(at),
            },
            end: self.moves.end,
            ..CueMoves::default()
        };
        for (bank, lanes) in [
            (Bank::Scene, recording.scene),
            (Bank::Output, recording.output),
        ] {
            for (index, thinner) in lanes.into_iter().enumerate() {
                let name = self
                    .side(bank)
                    .defs
                    .as_ref()
                    .and_then(|defs| defs.get(index))
                    .map(|def| def.name.clone());
                if let (Some(thinner), Some(name)) = (thinner, name) {
                    moves.bank_mut(bank).insert(name, thinner.finish());
                }
            }
        }
        Some(Recorded {
            section: recording.section,
            cue: recording.cue,
            moves,
        })
    }

    /// Ends the recording and forgets it.
    pub fn discard(&mut self) {
        self.recording = None;
    }
}

fn vec_of_none(len: usize) -> Vec<Option<Thinner>> {
    std::iter::repeat_with(|| None).take(len).collect()
}

impl Recording {
    /// Takes a move of one control: where it was at the last frame and where
    /// it is at this one.
    fn take(
        &mut self,
        bank: Bank,
        index: usize,
        def: &ControlDef,
        [(before, was), (at, now)]: [(Position, &Values); 2],
    ) {
        let lanes = match bank {
            Bank::Scene => &mut self.scene,
            Bank::Output => &mut self.output,
        };
        let Some(slot) = lanes.get_mut(index) else {
            return;
        };
        let shape = shape(def);
        // The first move is where the lane starts: until then the control is
        // the cue's own. Later the control has stood still since it was last
        // moved, and saying so keeps a pause from turning into a slow drift.
        if let Some(thinner) = slot.as_mut()
            && !matches!(shape, Shape::Presses)
        {
            thinner.push(before.of(self.base), *was);
        }
        slot.get_or_insert_with(|| Thinner::new(width(def), shape))
            .push(at.of(self.base), *now);
    }
}

#[cfg(test)]
mod tests;

// ============================================================================
// Module:       strobe_io::macros
// Description:  Performance Macros: the operator's curated, persistent set of
//               bindings, pinned and ordered by hand, that survive a scene
//               change by going unavailable instead of disappearing.
//
// Dependencies: crate::target; serde, serde_json; strobe-scene (ControlBank)
// ============================================================================

//! Performance Macros, stage 2 (UI_DESIGN section 8, D175).
//!
//! A macro is not a copy of a control. It is a *stable operator binding*:
//! a name, a [`Target`] (resolved against whatever scene is playing), a pin
//! and a place in the order. The set is global to the show and saved with
//! the rest of show control. Changing scene never deletes or reorders a
//! macro; one whose control is missing from the new scene is simply
//! unavailable until a scene that has it plays.
//!
//! A macro can also be a mapping's target ([`Target::Macro`]), which is how
//! a MIDI fader or an OSC address drives "the thing in macro slot 2" without
//! caring what it is today. The macro's optional `range` narrows what the
//! mapping may reach, and `aliases` are other names to try for a control
//! (so one macro can be "speed" in one scene and "rate" in the next).
//!
//! Ids are never reused, so a mapping that names a deleted macro stays
//! broken instead of silently driving a new one.
//!
//! ## Nothing is dropped (D713)
//!
//! A macro whose control the playing scene lacks is kept and reported
//! [unavailable](crate::target::State::Unavailable); one this build cannot
//! even read (a target kind from a newer version, a hand-edit) is kept as
//! [`Unreadable`], written back exactly as it was, and its id stays taken.
//! [`inspect`] says what each macro reaches in the scene that is playing,
//! through which name, and which other macros fight it for the same control.

use crate::target::{BankId, ControlRef, Flat, Resolution, Target, locate_control, matched_alias};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use strobe_scene::control::ControlBank;

/// How many identity colours a macro can take (indices `0..COLOURS` into
/// the theme's series ramp; the app draws them).
pub const COLOURS: u8 = 8;

/// The longest glide a macro may have, in seconds (D227).
pub const MAX_GLIDE: f32 = 10.0;

/// The narrowest reach a macro's range may have, as a fraction: a range
/// that collapses to a point would make every fader a constant.
pub const MIN_REACH: f32 = 0.01;

/// One Performance Macro.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Macro {
    /// Its id, unique within the set and never reused.
    #[serde(default)]
    pub id: u32,
    /// What the card says.
    pub name: String,
    /// What it acts on (never another macro).
    pub target: Target,
    /// Other names to try for a scene control, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// Shown in the strip under the preview.
    #[serde(default = "yes")]
    pub pinned: bool,
    /// Switched on. Off: shown muted, and ignores mappings.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// The part of the control's range a mapping may reach, as fractions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<[f32; 2]>,
    /// An identity colour, as an index into the theme's accents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u8>,
    /// How long, in seconds, the control takes to follow the macro (D227):
    /// a time constant, so a jumpy fader or a key still moves the picture
    /// smoothly. `None` writes straight through, as the control's own
    /// smoothing decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glide: Option<f32>,
    /// A keyboard key that drives it while held (D228), as the app writes
    /// a chord (`Shift+F5`, `Q`). Down is the top of its reach, up the
    /// bottom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

fn yes() -> bool {
    true
}

/// A range as [`MacroSet::set_range`] stores it.
fn clean_range(range: Option<[f32; 2]>) -> Option<[f32; 2]> {
    range.and_then(|[a, b]| {
        let (a, b) = (a.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
        if !(a.is_finite() && b.is_finite()) {
            return None;
        }
        let (mut low, mut high) = if a <= b { (a, b) } else { (b, a) };
        if high - low < MIN_REACH {
            high = (low + MIN_REACH).min(1.0);
            low = high - MIN_REACH;
        }
        let full = low <= f32::EPSILON && high >= 1.0 - f32::EPSILON;
        (!full).then_some([low, high])
    })
}

/// A glide as [`MacroSet::set_glide`] stores it.
fn clean_glide(glide: Option<f32>) -> Option<f32> {
    glide
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map(|seconds| seconds.min(MAX_GLIDE))
}

impl Macro {
    /// A pinned, enabled macro with no id yet (the set gives it one).
    pub fn new(name: &str, target: Target) -> Self {
        Self {
            id: 0,
            name: name.to_string(),
            target,
            aliases: Vec::new(),
            pinned: true,
            enabled: true,
            range: None,
            color: None,
            glide: None,
            key: None,
        }
    }
}

/// A macro in the file that this build cannot read (D713): kept as it
/// was written, saved back the same, and shown as broken, so a newer
/// version's macro or a typo in a hand-edit never costs the operator the
/// macro (or, as it once did, the whole set).
#[derive(Clone, Debug, PartialEq)]
pub struct Unreadable {
    /// The entry exactly as the file had it.
    pub raw: serde_json::Value,
    /// Why it could not be read, in serde's words.
    pub reason: String,
    /// Its place in the file's list, where it is written back.
    pub at: usize,
}

impl Unreadable {
    /// The name the entry gives itself, if it has one a person can read.
    pub fn name(&self) -> Option<&str> {
        self.raw.get("name").and_then(serde_json::Value::as_str)
    }

    /// The id the entry claims, which stays taken.
    pub fn id(&self) -> Option<u32> {
        self.raw
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .and_then(|id| u32::try_from(id).ok())
    }
}

/// The ordered set of macros.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MacroSet {
    macros: Vec<Macro>,
    next_id: u32,
    unreadable: Vec<Unreadable>,
}

/// The set as the file has it: each macro read on its own, so one that
/// cannot be read leaves the others standing.
#[derive(Default, Deserialize)]
#[serde(default)]
struct WireIn {
    macros: Vec<serde_json::Value>,
    next_id: u32,
}

/// One entry written back: a macro, or an unreadable one as it came.
#[derive(Serialize)]
#[serde(untagged)]
enum Entry<'a> {
    Read(&'a Macro),
    Kept(&'a serde_json::Value),
}

/// The set as it is written.
#[derive(Serialize)]
struct WireOut<'a> {
    macros: Vec<Entry<'a>>,
    next_id: u32,
}

impl Serialize for MacroSet {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut macros: Vec<Entry<'_>> = self.macros.iter().map(Entry::Read).collect();
        // In file order, each back at its place (or the end, if the set
        // has shrunk since).
        for kept in &self.unreadable {
            let at = kept.at.min(macros.len());
            macros.insert(at, Entry::Kept(&kept.raw));
        }
        WireOut {
            macros,
            next_id: self.next_id,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for MacroSet {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = WireIn::deserialize(deserializer)?;
        let mut set = Self {
            next_id: wire.next_id,
            ..Self::default()
        };
        for (at, raw) in wire.macros.into_iter().enumerate() {
            match serde_json::from_value::<Macro>(raw.clone()) {
                Ok(found) => set.macros.push(found),
                Err(error) => set.unreadable.push(Unreadable {
                    raw,
                    reason: error.to_string(),
                    at,
                }),
            }
        }
        Ok(set)
    }
}

impl MacroSet {
    /// Adds a macro and returns its id. Ids are never reused (see the module
    /// docs), except after a hand-edited counter left none to hand out
    /// (D376). With no id free at all (it would take four
    /// billion macros) nothing is added and the result is 0, which no macro
    /// has.
    pub fn add(&mut self, mut new: Macro) -> u32 {
        self.repair();
        let Some(id) = self.fresh_id() else {
            return 0;
        };
        new.id = id;
        self.macros.push(new);
        id
    }

    /// An id no macro in the set has, and the counter moved past it where it
    /// can be.
    ///
    /// Normally the counter plus one. A file edited by hand can leave the
    /// counter at `u32::MAX`, where that is an overflow: the counter then
    /// picks up again past the highest id in the set, which is what
    /// [`Self::repair`] promises of it. Only a set that holds `u32::MAX`
    /// itself has no id past its highest, and gets the smallest free one.
    fn fresh_id(&mut self) -> Option<u32> {
        if let Some(next) = self.next_id.checked_add(1) {
            self.next_id = next;
            return Some(next);
        }
        let highest = self.taken_ids().max().unwrap_or(0);
        if let Some(next) = highest.checked_add(1) {
            self.next_id = next;
            return Some(next);
        }
        let taken: std::collections::HashSet<u32> = self.taken_ids().collect();
        (1..=u32::MAX).find(|id| !taken.contains(id))
    }

    /// Every id in use: the macros' and the ones unreadable entries claim,
    /// which stay taken so a mapping naming one never drives a new macro.
    fn taken_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.macros
            .iter()
            .map(|m| m.id)
            .chain(self.unreadable.iter().filter_map(Unreadable::id))
    }

    /// Adds a macro for `target` unless the set already has one for it
    /// (pinning twice is not two cards). Returns the macro's id.
    pub fn pin(&mut self, name: &str, target: Target) -> u32 {
        if let Some(existing) = self.macros.iter_mut().find(|m| m.target == target) {
            existing.pinned = true;
            return existing.id;
        }
        self.add(Macro::new(name, target))
    }

    /// The macro with this id.
    pub fn get(&self, id: u32) -> Option<&Macro> {
        self.macros.iter().find(|m| m.id == id)
    }

    fn get_mut(&mut self, id: u32) -> Option<&mut Macro> {
        self.macros.iter_mut().find(|m| m.id == id)
    }

    /// Every macro, in order.
    pub fn all(&self) -> &[Macro] {
        &self.macros
    }

    /// The pinned macros, in order.
    pub fn pinned(&self) -> impl Iterator<Item = &Macro> {
        self.macros.iter().filter(|m| m.pinned)
    }

    /// How many macros there are.
    pub fn len(&self) -> usize {
        self.macros.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.macros.is_empty()
    }

    /// Deletes a macro. Its id is not reused.
    pub fn remove(&mut self, id: u32) {
        self.macros.retain(|m| m.id != id);
    }

    /// Moves a macro `delta` places (negative is earlier), staying within
    /// the set. Returns whether it moved.
    pub fn move_by(&mut self, id: u32, delta: isize) -> bool {
        let Some(from) = self.macros.iter().position(|m| m.id == id) else {
            return false;
        };
        let to = from
            .saturating_add_signed(delta)
            .min(self.macros.len().saturating_sub(1));
        if to == from {
            return false;
        }
        let moved = self.macros.remove(from);
        self.macros.insert(to, moved);
        true
    }

    /// Moves a macro past its next pinned neighbour, `earlier` or later,
    /// so the strip, which shows only pinned macros, visibly changes.
    /// Unpinned macros between them are stepped over. Returns whether it
    /// moved (false at either end of the pinned run).
    pub fn move_among_pinned(&mut self, id: u32, earlier: bool) -> bool {
        let Some(from) = self.macros.iter().position(|m| m.id == id) else {
            return false;
        };
        let to = if earlier {
            self.macros[..from].iter().rposition(|m| m.pinned)
        } else {
            self.macros[from + 1..]
                .iter()
                .position(|m| m.pinned)
                .map(|offset| from + 1 + offset)
        };
        let Some(to) = to else {
            return false;
        };
        let moved = self.macros.remove(from);
        self.macros.insert(to, moved);
        true
    }

    /// Moves a macro to `index` in the order (D713), as a drag drops it:
    /// the place it lands, counted before it is taken out, clamped to the
    /// set. Returns whether it moved.
    pub fn move_to(&mut self, id: u32, index: usize) -> bool {
        let Some(from) = self.macros.iter().position(|m| m.id == id) else {
            return false;
        };
        // Dropping below itself counts the gap it leaves.
        let to = if index > from {
            index.saturating_sub(1)
        } else {
            index
        }
        .min(self.macros.len().saturating_sub(1));
        if to == from {
            return false;
        }
        let moved = self.macros.remove(from);
        self.macros.insert(to, moved);
        true
    }

    /// The macros this build could not read, kept as written (D713).
    pub fn unreadable(&self) -> &[Unreadable] {
        &self.unreadable
    }

    /// Lets go of the unreadable entry at `index` in [`Self::unreadable`]:
    /// the operator's choice, never the loader's. Its id stays taken.
    pub fn forget_unreadable(&mut self, index: usize) {
        if index < self.unreadable.len() {
            self.unreadable.remove(index);
        }
    }

    /// Pins or unpins.
    pub fn set_pinned(&mut self, id: u32, pinned: bool) {
        if let Some(m) = self.get_mut(id) {
            m.pinned = pinned;
        }
    }

    /// Switches a macro on or off.
    pub fn set_enabled(&mut self, id: u32, enabled: bool) {
        if let Some(m) = self.get_mut(id) {
            m.enabled = enabled;
        }
    }

    /// Renames a macro.
    pub fn rename(&mut self, id: u32, name: &str) {
        if let Some(m) = self.get_mut(id) {
            m.name = name.to_string();
        }
    }

    /// Sets the names tried when the macro's own is not in a scene.
    pub fn set_aliases(&mut self, id: u32, aliases: Vec<String>) {
        if let Some(m) = self.get_mut(id) {
            m.aliases = aliases;
        }
    }

    /// Sets the part of the control's range a mapping may reach, as
    /// fractions (D210). The ends are clamped to `0..1` and put in order,
    /// and kept at least [`MIN_REACH`] apart; the full range is stored as
    /// `None`, so the file holds only real changes.
    pub fn set_range(&mut self, id: u32, range: Option<[f32; 2]>) {
        if let Some(m) = self.get_mut(id) {
            m.range = clean_range(range);
        }
    }

    /// Sets or clears macro `id`'s glide, in seconds; zero, negative and
    /// non-finite clear it, and it is capped at [`MAX_GLIDE`].
    pub fn set_glide(&mut self, id: u32, glide: Option<f32>) {
        if let Some(m) = self.get_mut(id) {
            m.glide = clean_glide(glide);
        }
    }

    /// Sets or clears macro `id`'s key. A key another macro holds is taken
    /// from it, so one key never drives two macros.
    pub fn set_key(&mut self, id: u32, key: Option<String>) {
        let key = key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
        if let Some(wanted) = key.as_deref() {
            for other in self.macros.iter_mut().filter(|m| m.id != id) {
                if other
                    .key
                    .as_deref()
                    .is_some_and(|k| k.eq_ignore_ascii_case(wanted))
                {
                    other.key = None;
                }
            }
        }
        if let Some(m) = self.get_mut(id) {
            m.key = key;
        }
    }

    /// Sets the identity colour, an index below [`COLOURS`]; anything
    /// else is no colour.
    pub fn set_color(&mut self, id: u32, color: Option<u8>) {
        if let Some(m) = self.get_mut(id) {
            m.color = color.filter(|c| *c < COLOURS);
        }
    }

    /// The macro that drives `target`, if there is one.
    pub fn for_target(&self, target: &Target) -> Option<&Macro> {
        self.macros.iter().find(|m| m.target == *target)
    }

    /// Points a macro at a different target. A macro cannot point at a
    /// macro; that is refused (returns false).
    pub fn retarget(&mut self, id: u32, target: Target) -> bool {
        if matches!(target, Target::Macro { .. }) {
            return false;
        }
        match self.get_mut(id) {
            Some(m) => {
                m.target = target;
                true
            }
            None => false,
        }
    }

    /// Makes ids unique and `next_id` past all of them: a file edited by
    /// hand may have left zeros, duplicates or a counter at the top of its
    /// range. It also puts every macro's range, glide and colour where the
    /// setters would have: a hand-written `"glide": 600` or an inverted
    /// range would otherwise reach the control as written.
    pub fn repair(&mut self) {
        for m in &mut self.macros {
            m.range = clean_range(m.range);
            m.glide = clean_glide(m.glide);
            m.color = m.color.filter(|c| *c < COLOURS);
        }
        // An unreadable entry's id is taken: a readable macro sharing it
        // would be shadowed by it in a mapping, so the readable one moves.
        let mut seen: std::collections::HashSet<u32> =
            self.unreadable.iter().filter_map(Unreadable::id).collect();
        let mut stale = Vec::new();
        for (index, m) in self.macros.iter().enumerate() {
            if m.id == 0 || !seen.insert(m.id) {
                stale.push(index);
            }
        }
        // An unreadable entry's id stays taken too.
        let highest = self.taken_ids().max().unwrap_or(0);
        self.next_id = self.next_id.max(highest);
        for index in stale {
            // None only when every id is taken, which cannot happen.
            let Some(id) = self.fresh_id() else {
                break;
            };
            if let Some(m) = self.macros.get_mut(index) {
                m.id = id;
            }
        }
    }
}

/// What one macro reaches in the scene that is playing (D713).
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    /// A control, found by the rules in [`crate::target`] and no others.
    Control {
        /// Its bank, index and component.
        at: ControlRef,
        /// The control's name as the scene declares it.
        name: String,
        /// The alias that found it, when the macro's own name did not.
        alias: Option<String>,
    },
    /// The target is not a control (a command, a cue, a preset, a fav
    /// slot, an action): there is nothing to find in a bank.
    NotAControl,
    /// Not found here, and why.
    Missing {
        /// The names tried, in order: the target's, then its aliases.
        tried: Vec<String>,
        /// The state and its reason (unavailable, or broken).
        why: Resolution,
    },
}

/// One macro's resolution, as the MAP pane shows it (D713).
#[derive(Clone, Debug, PartialEq)]
pub struct Inspection {
    /// What it reaches.
    pub reach: Reach,
    /// The other switched-on macros that drive the same control, by id, in
    /// the set's order: two writers fighting over one value. Empty for a
    /// switched-off macro.
    pub conflicts: Vec<u32>,
}

/// Whether two located controls are the same value: one bank, one index,
/// and the same component (or either one driving the whole control).
fn overlaps(a: &ControlRef, b: &ControlRef) -> bool {
    a.bank == b.bank
        && a.index == b.index
        && (a.component.is_none() || b.component.is_none() || a.component == b.component)
}

/// Resolves every macro against the playing scene's controls and the meta
/// controls (D713), in the set's order: what each reaches, through which
/// name, and which others fight it for the same control.
///
/// Two switched-on macros conflict when they reach the same control here,
/// or, when neither is found, when they name exactly the same target (they
/// will fight wherever it plays). Nothing is matched fuzzily: this uses
/// [`locate_control`], the engine's own lookup.
pub fn inspect(
    set: &MacroSet,
    scene: Option<&ControlBank>,
    meta: Option<&ControlBank>,
) -> Vec<Inspection> {
    let reaches: Vec<Reach> = set
        .all()
        .iter()
        .map(|found| reach(found, scene, meta))
        .collect();
    set.all()
        .iter()
        .zip(&reaches)
        .map(|(found, mine)| {
            let conflicts = if found.enabled {
                set.all()
                    .iter()
                    .zip(&reaches)
                    .filter(|(other, theirs)| {
                        other.id != found.id && other.enabled && fight(found, mine, other, theirs)
                    })
                    .map(|(other, _)| other.id)
                    .collect()
            } else {
                Vec::new()
            };
            Inspection {
                reach: mine.clone(),
                conflicts,
            }
        })
        .collect()
}

/// Whether macros `a` and `b` drive the same value.
fn fight(a: &Macro, reach_a: &Reach, b: &Macro, reach_b: &Reach) -> bool {
    match (reach_a, reach_b) {
        (Reach::Control { at: x, .. }, Reach::Control { at: y, .. }) => overlaps(x, y),
        (Reach::Missing { .. }, Reach::Missing { .. }) => a.target == b.target,
        (Reach::Control { .. } | Reach::Missing { .. } | Reach::NotAControl, _) => false,
    }
}

/// What macro `found` reaches.
fn reach(found: &Macro, scene: Option<&ControlBank>, meta: Option<&ControlBank>) -> Reach {
    let name = match &found.target {
        Target::Control { name, .. } | Target::Meta { name, .. } => name,
        Target::Command { .. }
        | Target::Cue { .. }
        | Target::FavSlot { .. }
        | Target::Preset { .. }
        | Target::Deck
        | Target::DeckMode
        | Target::Window { .. }
        | Target::Macro { .. }
        | Target::Action(_) => return Reach::NotAControl,
    };
    // Its own lookup, switched on or not: the operator asks what it would
    // reach.
    let flat = Flat {
        target: &found.target,
        aliases: &found.aliases,
        range: found.range,
        glide: found.glide,
    };
    match locate_control(&flat, scene, meta) {
        Ok(at) => {
            let bank = match at.bank {
                BankId::Scene => scene,
                BankId::Meta => meta,
            };
            let declared = bank
                .and_then(|bank| bank.defs().get(at.index))
                .map_or_else(|| name.clone(), |def| def.name.clone());
            let alias = bank
                .and_then(|bank| matched_alias(bank, name, &found.aliases))
                .map(str::to_string);
            Reach::Control {
                at,
                name: declared,
                alias,
            }
        }
        Err(why) => Reach::Missing {
            tried: std::iter::once(name.clone())
                .chain(found.aliases.iter().cloned())
                .collect(),
            why,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn set() -> MacroSet {
        let mut set = MacroSet::default();
        set.add(Macro::new("A", Target::control("a")));
        set.add(Macro::new("B", Target::control("b")));
        set.add(Macro::new("C", Target::control("c")));
        set
    }

    fn names(set: &MacroSet) -> Vec<&str> {
        set.all().iter().map(|m| m.name.as_str()).collect()
    }

    #[test]
    fn ids_are_assigned_in_order_and_never_reused() {
        let mut set = set();
        let ids: Vec<u32> = set.all().iter().map(|m| m.id).collect();
        assert_eq!(ids, vec![1, 2, 3], "ids");
        set.remove(3);
        let next = set.add(Macro::new("D", Target::control("d")));
        assert_eq!(next, 4, "3 is not handed out again");
    }

    #[test]
    fn reordering_moves_one_macro_and_stops_at_the_ends() {
        let mut set = set();
        assert!(set.move_by(3, -1), "C up");
        assert_eq!(names(&set), vec!["A", "C", "B"], "after C up");
        assert!(set.move_by(1, 5), "A far down clamps to the end");
        assert_eq!(names(&set), vec!["C", "B", "A"], "after A down");
        assert!(!set.move_by(1, 1), "already last");
        assert!(
            !set.move_by(2, -9) || names(&set)[0] == "B",
            "clamped to the top"
        );
        assert!(!set.move_by(99, 1), "unknown id");
    }

    #[test]
    fn pinning_a_target_twice_is_one_card() {
        let mut set = set();
        set.set_pinned(1, false);
        let again = set.pin("Another A", Target::control("a"));
        assert_eq!(again, 1, "the existing macro");
        assert_eq!(set.len(), 3, "no new card");
        assert!(
            set.get(1).is_some_and(|m| m.pinned),
            "and it is pinned again"
        );
        let fresh = set.pin("D", Target::control("d"));
        assert_eq!(fresh, 4, "a new target is a new macro");
    }

    #[test]
    fn moving_among_pinned_steps_over_unpinned_macros() {
        let mut set = set();
        set.set_pinned(2, false);
        assert!(set.move_among_pinned(1, false), "A moves past C");
        assert_eq!(names(&set), vec!["B", "C", "A"], "A is after C");
        let strip: Vec<&str> = set.pinned().map(|m| m.name.as_str()).collect();
        assert_eq!(strip, vec!["C", "A"], "the strip changed");
        assert!(!set.move_among_pinned(1, false), "A is last pinned");
        assert!(set.move_among_pinned(1, true), "and back");
        let strip: Vec<&str> = set.pinned().map(|m| m.name.as_str()).collect();
        assert_eq!(strip, vec!["A", "C"], "strip restored");
        assert!(!set.move_among_pinned(1, true), "A is first pinned");
    }

    #[test]
    fn unpinned_macros_stay_in_the_set_but_leave_the_strip() {
        let mut set = set();
        set.set_pinned(2, false);
        let pinned: Vec<&str> = set.pinned().map(|m| m.name.as_str()).collect();
        assert_eq!(pinned, vec!["A", "C"], "strip");
        assert_eq!(set.len(), 3, "set");
    }

    #[test]
    fn a_macro_cannot_be_retargeted_at_a_macro() {
        let mut set = set();
        assert!(!set.retarget(1, Target::Macro { id: 2 }), "refused");
        assert!(set.retarget(1, Target::meta("hue")), "meta is fine");
        assert_eq!(
            set.get(1).map(|m| m.target.clone()),
            Some(Target::meta("hue")),
            "retargeted"
        );
    }

    #[test]
    fn a_hand_edited_file_with_zero_or_duplicate_ids_is_repaired() -> Result<()> {
        let text = r#"{ "macros": [
            { "name": "A", "target": { "kind": "control", "name": "a" } },
            { "id": 5, "name": "B", "target": { "kind": "control", "name": "b" } },
            { "id": 5, "name": "C", "target": { "kind": "control", "name": "c" } }
        ] }"#;
        let mut set: MacroSet = serde_json::from_str(text)?;
        set.repair();
        let mut ids: Vec<u32> = set.all().iter().map(|m| m.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 3, "unique: {ids:?}");
        assert!(ids.iter().all(|id| *id > 0), "non-zero: {ids:?}");
        assert!(
            set.all().iter().all(|m| m.pinned && m.enabled),
            "defaults are on"
        );
        let next = set.add(Macro::new("D", Target::control("d")));
        assert!(!ids.contains(&next), "a fresh id");
        Ok(())
    }

    fn ids(set: &MacroSet) -> Vec<u32> {
        set.all().iter().map(|m| m.id).collect()
    }

    #[test]
    fn a_counter_at_the_top_of_its_range_picks_up_past_the_existing_ids() -> Result<()> {
        // A hand-edited file: `next_id` is u32::MAX, so `+ 1` would overflow
        // (a panic in a debug build, a wrap to 0 in a release one).
        let text = r#"{ "macros": [
            { "id": 1, "name": "A", "target": { "kind": "control", "name": "a" } },
            { "id": 7, "name": "B", "target": { "kind": "control", "name": "b" } }
        ], "next_id": 4294967295 }"#;
        let mut set: MacroSet = serde_json::from_str(text)?;
        assert_eq!(
            set.add(Macro::new("C", Target::control("c"))),
            8,
            "past the highest id in the set"
        );
        assert_eq!(
            set.add(Macro::new("D", Target::control("d"))),
            9,
            "and the counter works normally again"
        );
        assert_eq!(ids(&set), vec![1, 7, 8, 9], "all unique");
        Ok(())
    }

    #[test]
    fn a_macro_holding_the_highest_possible_id_leaves_the_smallest_free_one() {
        let mut set = set();
        set.next_id = u32::MAX;
        if let Some(last) = set.macros.last_mut() {
            last.id = u32::MAX;
        }
        // ids are now 1, 2, MAX.
        assert_eq!(set.add(Macro::new("D", Target::control("d"))), 3, "the gap");
        assert_eq!(
            set.add(Macro::new("E", Target::control("e"))),
            4,
            "the next"
        );
        let mut all = ids(&set);
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 5, "no id twice: {all:?}");
    }

    #[test]
    fn repairing_duplicates_with_the_counter_at_the_top_does_not_overflow() -> Result<()> {
        let text = r#"{ "macros": [
            { "id": 5, "name": "A", "target": { "kind": "control", "name": "a" } },
            { "id": 5, "name": "B", "target": { "kind": "control", "name": "b" } },
            { "id": 0, "name": "C", "target": { "kind": "control", "name": "c" } }
        ], "next_id": 4294967295 }"#;
        let mut set: MacroSet = serde_json::from_str(text)?;
        set.repair();
        let mut all = ids(&set);
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 3, "unique: {all:?}");
        assert!(all.iter().all(|id| *id > 0), "non-zero: {all:?}");
        Ok(())
    }

    #[test]
    fn a_range_is_ordered_clamped_kept_open_and_full_is_none() -> Result<()> {
        let mut set = MacroSet::default();
        let id = set.add(Macro::new("Speed", Target::control("speed")));
        let range = |set: &MacroSet| set.get(id).and_then(|m| m.range);
        set.set_range(id, Some([0.8, 0.2]));
        assert_eq!(range(&set), Some([0.2, 0.8]), "put in order");
        set.set_range(id, Some([-1.0, 0.5]));
        assert_eq!(range(&set), Some([0.0, 0.5]), "clamped");
        set.set_range(id, Some([0.5, 0.5]));
        let kept = range(&set).ok_or_else(|| anyhow::anyhow!("a range"))?;
        assert!(
            kept[1] - kept[0] >= MIN_REACH - 1e-6,
            "never a point: {kept:?}"
        );
        set.set_range(id, Some([1.0, 1.0]));
        let top = range(&set).ok_or_else(|| anyhow::anyhow!("a range"))?;
        assert!(
            top[1] <= 1.0 && top[1] - top[0] >= MIN_REACH - 1e-6,
            "at the top: {top:?}"
        );
        set.set_range(id, Some([0.0, 1.0]));
        assert_eq!(range(&set), None, "the full range is no range");
        set.set_color(id, Some(3));
        assert_eq!(set.get(id).and_then(|m| m.color), Some(3), "a colour");
        set.set_color(id, Some(COLOURS));
        assert_eq!(
            set.get(id).and_then(|m| m.color),
            None,
            "out of the palette is none"
        );
        assert_eq!(
            set.for_target(&Target::control("speed")).map(|m| m.id),
            Some(id),
            "found by target"
        );
        Ok(())
    }

    #[test]
    fn a_hand_edited_range_glide_and_colour_are_put_right_on_repair() -> Result<()> {
        let text = r#"{ "macros": [
            { "id": 1, "name": "A", "target": { "kind": "control", "name": "a" },
              "range": [0.9, 0.1], "glide": 600, "color": 40 },
            { "id": 2, "name": "B", "target": { "kind": "control", "name": "b" },
              "glide": -2 }
        ], "next_id": 2 }"#;
        let mut set: MacroSet = serde_json::from_str(text)?;
        set.repair();
        let a = set.get(1).ok_or_else(|| anyhow::anyhow!("macro 1"))?;
        assert_eq!(a.range, Some([0.1, 0.9]), "range put in order");
        assert_eq!(a.glide, Some(MAX_GLIDE), "glide capped");
        assert_eq!(a.color, None, "colour outside the palette");
        let b = set.get(2).ok_or_else(|| anyhow::anyhow!("macro 2"))?;
        assert_eq!(b.glide, None, "a negative glide is none");
        Ok(())
    }

    #[test]
    fn the_set_round_trips_through_json() -> Result<()> {
        let mut set = set();
        set.set_aliases(2, vec!["bee".into()]);
        set.set_enabled(3, false);
        let text = serde_json::to_string(&set)?;
        assert_eq!(serde_json::from_str::<MacroSet>(&text)?, set, "round trip");
        Ok(())
    }

    // ------------------------------------------------- D713: order, states

    #[test]
    fn a_drag_moves_a_macro_to_where_it_lands_and_the_order_is_saved() -> Result<()> {
        let mut set = set();
        assert!(set.move_to(1, 3), "A dropped below C");
        assert_eq!(names(&set), vec!["B", "C", "A"], "after the drop");
        assert!(set.move_to(1, 0), "A dropped at the top");
        assert_eq!(names(&set), vec!["A", "B", "C"], "back on top");
        assert!(!set.move_to(2, 2), "B dropped just below itself stays");
        assert!(!set.move_to(2, 1), "B dropped on itself stays");
        assert!(!set.move_to(3, 99), "far below the last is still last");
        assert!(!set.move_to(99, 0), "unknown id");
        set.move_to(3, 0);
        let text = serde_json::to_string(&set)?;
        let loaded: MacroSet = serde_json::from_str(&text)?;
        assert_eq!(
            names(&loaded),
            vec!["C", "A", "B"],
            "the order survives a save"
        );
        Ok(())
    }

    const WITH_AN_UNREADABLE: &str = r#"{ "macros": [
        { "id": 1, "name": "A", "target": { "kind": "control", "name": "a" } },
        { "id": 9, "name": "Laser", "target": { "kind": "laser", "beam": 2 } },
        { "id": 2, "name": "B", "target": { "kind": "control", "name": "b" } }
    ], "next_id": 2 }"#;

    #[test]
    fn a_macro_this_build_cannot_read_is_kept_and_written_back_in_its_place() -> Result<()> {
        let mut set: MacroSet = serde_json::from_str(WITH_AN_UNREADABLE)?;
        set.repair();
        assert_eq!(names(&set), vec!["A", "B"], "the readable ones work");
        let kept = set
            .unreadable()
            .first()
            .ok_or_else(|| anyhow::anyhow!("the unreadable one is kept"))?;
        assert_eq!(kept.name(), Some("Laser"), "named");
        assert_eq!(kept.id(), Some(9), "its id");
        assert!(kept.reason.contains("laser"), "says why: {}", kept.reason);
        let next = set.add(Macro::new("C", Target::control("c")));
        assert_eq!(next, 10, "its id stays taken");
        let written: serde_json::Value = serde_json::to_value(&set)?;
        let original: serde_json::Value = serde_json::from_str(WITH_AN_UNREADABLE)?;
        assert_eq!(
            written["macros"][1], original["macros"][1],
            "written back exactly, at its place"
        );
        let again: MacroSet = serde_json::from_value(written)?;
        assert_eq!(
            again.unreadable().len(),
            1,
            "and kept again on the next load"
        );
        assert_eq!(again.len(), 3, "beside the others");
        let mut forgotten = again;
        forgotten.forget_unreadable(0);
        assert!(
            forgotten.unreadable().is_empty(),
            "only when the operator says"
        );
        Ok(())
    }

    fn bank(controls: &[&str]) -> Result<ControlBank> {
        let mut defs = Vec::new();
        for json in controls {
            let raw: strobe_scene::json::RawControl = serde_json::from_str(json)?;
            defs.push(strobe_scene::control::ControlDef::from_raw(&raw)?);
        }
        Ok(ControlBank::new(defs)?)
    }

    fn scene() -> Result<ControlBank> {
        bank(&[
            r#"{ "NAME": "Speed", "TYPE": "slider", "UI_GROUP": "Motion" }"#,
            r#"{ "NAME": "rate", "TYPE": "slider" }"#,
            r#"{ "NAME": "pad", "TYPE": "xy" }"#,
        ])
    }

    /// Speed by name, Rate by an alias, a missing one, two fighting over
    /// Speed, the pad's two halves, and a command.
    fn rig() -> MacroSet {
        let mut set = MacroSet::default();
        set.add(Macro::new("Speed", Target::control("speed")));
        let rate = set.add(Macro::new("Rate", Target::control("tempo")));
        set.set_aliases(rate, vec!["rate".into()]);
        set.add(Macro::new("Gone", Target::control("warp")));
        let also = set.add(Macro::new("Also speed", Target::control("velocity")));
        set.set_aliases(also, vec!["Motion/Speed".into()]);
        set.add(Macro::new(
            "Pad x",
            Target::Control {
                name: "pad".into(),
                component: Some(0),
            },
        ));
        set.add(Macro::new(
            "Pad y",
            Target::Control {
                name: "pad".into(),
                component: Some(1),
            },
        ));
        set.add(Macro::new("Next", Target::command("next_scene")));
        set
    }

    #[test]
    fn inspection_names_what_each_macro_reaches_and_through_which_name() -> Result<()> {
        let scene = scene()?;
        let set = rig();
        let seen = inspect(&set, Some(&scene), None);
        assert_eq!(seen.len(), set.len(), "one per macro");
        let Some(Reach::Control { at, name, alias }) = seen.first().map(|i| &i.reach) else {
            return Err(anyhow::anyhow!("Speed resolves: {seen:?}"));
        };
        assert_eq!(
            (at.index, name.as_str(), alias),
            (0, "Speed", &None),
            "by name"
        );
        let Some(Reach::Control { name, alias, .. }) = seen.get(1).map(|i| &i.reach) else {
            return Err(anyhow::anyhow!("Rate resolves: {seen:?}"));
        };
        assert_eq!(
            (name.as_str(), alias.as_deref()),
            ("rate", Some("rate")),
            "through its alias"
        );
        let Some(Reach::Missing { tried, why }) = seen.get(2).map(|i| &i.reach) else {
            return Err(anyhow::anyhow!("Gone is missing: {seen:?}"));
        };
        assert_eq!(tried, &vec!["warp".to_string()], "what it tried");
        assert_eq!(
            why.state,
            crate::target::State::Unavailable,
            "unavailable, not broken"
        );
        assert_eq!(
            seen.get(6).map(|i| &i.reach),
            Some(&Reach::NotAControl),
            "a command has no control to find"
        );
        Ok(())
    }

    #[test]
    fn two_macros_on_one_control_conflict_and_nothing_else_does() -> Result<()> {
        let scene = scene()?;
        let mut set = rig();
        let conflicts = |set: &MacroSet| -> Vec<Vec<u32>> {
            inspect(set, Some(&scene), None)
                .into_iter()
                .map(|i| i.conflicts)
                .collect()
        };
        let seen = conflicts(&set);
        assert_eq!(seen.first(), Some(&vec![4]), "Speed fights Also speed");
        assert_eq!(seen.get(3), Some(&vec![1]), "and the other way round");
        assert!(
            seen.get(1).is_some_and(Vec::is_empty) && seen.get(2).is_some_and(Vec::is_empty),
            "Rate and Gone fight nobody: {seen:?}"
        );
        assert!(
            seen.get(4).is_some_and(Vec::is_empty) && seen.get(5).is_some_and(Vec::is_empty),
            "the pad's two halves are different values: {seen:?}"
        );
        set.set_enabled(4, false);
        let seen = conflicts(&set);
        assert!(
            seen.first().is_some_and(Vec::is_empty) && seen.get(3).is_some_and(Vec::is_empty),
            "a switched-off macro fights nobody: {seen:?}"
        );
        Ok(())
    }

    #[test]
    fn missing_and_conflicting_states_survive_a_save_and_a_load() -> Result<()> {
        let scene = scene()?;
        let mut set = rig();
        // Two macros naming the same missing control fight wherever it plays.
        set.add(Macro::new("Warp too", Target::control("warp")));
        let before = inspect(&set, Some(&scene), None);
        let text = serde_json::to_string(&set)?;
        let mut loaded: MacroSet = serde_json::from_str(&text)?;
        loaded.repair();
        assert_eq!(loaded, set, "the set itself");
        let after = inspect(&loaded, Some(&scene), None);
        assert_eq!(after, before, "every reach, missing state and conflict");
        assert_eq!(
            after.get(2).map(|i| i.conflicts.clone()),
            Some(vec![8]),
            "the missing pair still conflict"
        );
        // No scene at all: the scene macros are missing, none is dropped.
        let idle = inspect(&loaded, None, None);
        assert_eq!(idle.len(), loaded.len(), "every macro is still there");
        assert!(
            idle.iter()
                .take(6)
                .all(|i| matches!(i.reach, Reach::Missing { .. })),
            "missing until a scene plays: {idle:?}"
        );
        Ok(())
    }
}

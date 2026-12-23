// ============================================================================
// Module:       strobe_app::ui::control_undo
// Description:  A short ring of snapshots of a scene's control values, taken
//               before a Default, Random or Reset all, a preset recall or a
//               scene's controls are otherwise swept, and the count of
//               controls moved off their defaults. Pure, no egui.
//
// Dependencies: strobe-scene (ControlBank, ControlKind, Values)
// ============================================================================

//! Undo for control changes (backlog U-20, D931).
//!
//! A group's Default and Random buttons used to change the bank at once, with
//! no way back. [`ControlUndo`] keeps the last [`DEPTH`] states of the
//! playing scene's controls, each one taken just before a sweeping change,
//! and [`ControlUndo::undo`] puts the newest back. A snapshot is the target of
//! every control that is not a bang (a bang has no value to restore), and what
//! each control reacts to (D1222), so the restore is bit for bit.
//!
//! A snapshot belongs to the scene it was taken on: undoing on another scene
//! is refused, and a scene change drops them all, so a stale one can never
//! write into a different scene's controls.
//!
//! [`modified`] counts the controls whose target is not their default, for
//! the Controls pane's "changed" mark.

use std::collections::VecDeque;
use strobe_scene::control::def::Values;
use strobe_scene::control::{ControlBank, ControlKind, Reaction};

/// How many states are kept.
pub const DEPTH: usize = 5;

/// One saved state of a bank: a target per control, `None` for a bang.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// The scene it was taken on.
    scene: String,
    /// Each control's target, in the bank's order.
    targets: Vec<Option<Values>>,
    /// What reacts, and to what, by control index.
    reactions: Vec<(usize, Reaction)>,
}

impl Snapshot {
    /// The state of `bank` now, on scene `scene`.
    pub fn take(scene: &str, bank: &ControlBank) -> Self {
        Self {
            scene: scene.to_string(),
            targets: (0..bank.defs().len())
                .map(|index| {
                    let def = bank.defs().get(index)?;
                    if matches!(def.kind, ControlKind::Bang(_)) {
                        return None;
                    }
                    bank.target(index).copied()
                })
                .collect(),
            reactions: bank.reactions().map(|(index, r)| (index, *r)).collect(),
        }
    }

    /// The scene it belongs to.
    pub fn scene(&self) -> &str {
        &self.scene
    }

    /// Writes it back into `bank`, target by target, and makes it react
    /// as it did. A reaction still running is not started over.
    pub fn restore(&self, bank: &mut ControlBank) {
        for (index, saved) in self.targets.iter().enumerate() {
            let Some(saved) = saved else { continue };
            let dims = bank.defs().get(index).map_or(0, |def| def.dims());
            if let Some(values) = saved.get(..dims) {
                bank.set(index, None, values);
            }
        }
        for index in 0..self.targets.len() {
            match self.reactions.iter().find(|(at, _)| *at == index) {
                Some((_, reaction)) => bank.set_reaction(index, *reaction),
                None => {
                    bank.clear_reaction(index);
                }
            }
        }
    }

    /// Whether any control of `bank` is not at the value saved here (a
    /// bang never differs), or reacts otherwise than it did. Allocates nothing: the "modified" dot on the
    /// active preset asks it every frame (U-20, D968).
    pub fn differs_from(&self, bank: &ControlBank) -> bool {
        let reacts = bank.reactions().map(|(index, r)| (index, *r));
        if !reacts.eq(self.reactions.iter().copied()) {
            return true;
        }
        self.targets.iter().enumerate().any(|(index, saved)| {
            let Some(saved) = saved else { return false };
            let dims = bank.defs().get(index).map_or(0, |def| def.dims());
            match (bank.target(index), saved.get(..dims)) {
                (Some(now), Some(then)) => now.get(..dims) != Some(then),
                (None, _) | (_, None) => false,
            }
        })
    }
}

/// The last few states of the playing scene's controls.
#[derive(Debug, Default)]
pub struct ControlUndo {
    ring: VecDeque<Snapshot>,
}

impl ControlUndo {
    /// Saves `bank`'s controls as they are now, on scene `scene`. The oldest
    /// of [`DEPTH`] states falls off. A state equal to the newest is not
    /// kept twice: pressing Random on a bank that did not move is no step.
    pub fn push(&mut self, scene: &str, bank: &ControlBank) {
        let snapshot = Snapshot::take(scene, bank);
        if self.ring.back() == Some(&snapshot) {
            return;
        }
        if self.ring.len() >= DEPTH {
            self.ring.pop_front();
        }
        self.ring.push_back(snapshot);
    }

    /// Whether there is a state to go back to on scene `scene`.
    pub fn can_undo(&self, scene: &str) -> bool {
        self.ring.back().is_some_and(|s| s.scene == scene)
    }

    /// How many states are kept.
    pub fn len(&self) -> usize {
        self.ring.len()
    }

    /// Whether none is kept.
    pub fn is_empty(&self) -> bool {
        self.ring.is_empty()
    }

    /// Puts the newest state back on `bank`, if it was taken on `scene`.
    /// Returns whether it did.
    pub fn undo(&mut self, scene: &str, bank: &mut ControlBank) -> bool {
        if !self.can_undo(scene) {
            return false;
        }
        let Some(snapshot) = self.ring.pop_back() else {
            return false;
        };
        snapshot.restore(bank);
        true
    }

    /// Lets every state go: the scene changed.
    pub fn clear(&mut self) {
        self.ring.clear();
    }
}

/// Whether control `index` of `bank` is off its default (a bang never is).
pub fn is_changed(bank: &ControlBank, index: usize) -> bool {
    let Some(def) = bank.defs().get(index) else {
        return false;
    };
    if matches!(def.kind, ControlKind::Bang(_)) {
        return false;
    }
    let dims = def.dims();
    match (bank.target(index), def.default.get(..dims)) {
        (Some(target), Some(default)) => target.get(..dims) != Some(default),
        (None, _) | (_, None) => false,
    }
}

/// How many controls of `bank` are not at their default (a bang never is).
pub fn modified(bank: &ControlBank) -> usize {
    (0..bank.defs().len())
        .filter(|index| is_changed(bank, *index))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use strobe_scene::scene::SceneDef;

    fn bank() -> Result<ControlBank> {
        let json = r#"{ "CONTROLS": [
            { "NAME": "speed", "TYPE": "slider", "MIN": 0.0, "MAX": 2.0, "DEFAULT": 0.7 },
            { "NAME": "centre", "TYPE": "xy" },
            { "NAME": "flash", "TYPE": "bang" },
            { "NAME": "mode", "TYPE": "dropdown", "LABELS": ["a", "b"], "VALUES": [0, 1] }
        ] }"#;
        Ok(ControlBank::new(SceneDef::parse(json, "t")?.controls)?)
    }

    fn targets(bank: &ControlBank) -> Vec<Option<Values>> {
        (0..bank.defs().len())
            .map(|i| bank.target(i).copied())
            .collect()
    }

    #[test]
    fn random_then_undo_restores_the_bank_bit_for_bit() -> Result<()> {
        let mut bank = bank()?;
        bank.set(0, None, &[1.25]);
        let before = targets(&bank);
        let mut undo = ControlUndo::default();
        undo.push("scene", &bank);
        let mut seed = 0.37_f32;
        for index in 0..bank.defs().len() {
            bank.randomize(index, || {
                seed = (seed * 7.31 + 0.11).fract();
                seed
            });
        }
        assert_ne!(targets(&bank), before, "random moved something");
        assert!(undo.undo("scene", &mut bank), "undo had a state");
        assert_eq!(targets(&bank), before, "the same bits came back");
        assert!(!undo.undo("scene", &mut bank), "and it is spent");
        Ok(())
    }

    #[test]
    fn the_ring_keeps_five_and_refuses_another_scene() -> Result<()> {
        let mut bank = bank()?;
        let mut undo = ControlUndo::default();
        for step in 0..8 {
            bank.set(0, None, &[step as f32 * 0.2]);
            undo.push("scene", &bank);
        }
        assert_eq!(undo.len(), DEPTH, "the oldest fell off");
        assert!(!undo.can_undo("other"), "another scene's undo is refused");
        assert!(!undo.undo("other", &mut bank), "and does nothing");
        assert_eq!(undo.len(), DEPTH, "keeping its states");
        undo.clear();
        assert!(undo.is_empty(), "a scene change lets them go");
        Ok(())
    }

    #[test]
    fn a_snapshot_knows_when_the_bank_moved_off_it() -> Result<()> {
        let mut bank = bank()?;
        bank.set(0, None, &[1.25]);
        let saved = Snapshot::take("scene", &bank);
        assert!(!saved.differs_from(&bank), "just taken");
        bank.set(2, None, &[1.0]);
        assert!(!saved.differs_from(&bank), "a bang is not a value");
        bank.set(0, None, &[1.5]);
        assert!(saved.differs_from(&bank), "the slider moved");
        saved.restore(&mut bank);
        assert!(!saved.differs_from(&bank), "restored");
        assert_eq!(saved.scene(), "scene", "it remembers its scene");
        Ok(())
    }

    #[test]
    fn a_state_that_did_not_change_is_not_a_step() -> Result<()> {
        let bank = bank()?;
        let mut undo = ControlUndo::default();
        undo.push("scene", &bank);
        undo.push("scene", &bank);
        assert_eq!(undo.len(), 1, "one state, not two");
        Ok(())
    }

    #[test]
    fn modified_counts_controls_off_their_default_and_not_bangs() -> Result<()> {
        let mut bank = bank()?;
        assert_eq!(modified(&bank), 0, "a fresh bank is unchanged");
        bank.set(0, None, &[1.5]);
        bank.set(2, None, &[1.0]);
        bank.set(3, None, &[1.0]);
        assert_eq!(
            modified(&bank),
            2,
            "the slider and the dropdown, not the bang"
        );
        bank.set_default(0);
        assert_eq!(modified(&bank), 1, "back to default is not counted");
        Ok(())
    }
}

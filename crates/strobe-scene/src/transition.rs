// ============================================================================
// Module:       strobe_scene::transition
// Description:  The live values of a scene's HARD_TRANSITIONS and
//               SMOOTH_TRANSITIONS uniforms: a new look on each song change.
//
// Dependencies: crate::scene
// ============================================================================

//! What a song change does to a scene (D489).
//!
//! SSF gives a scene two ways to change its look when the music does:
//!
//! - **`HARD_TRANSITIONS`**: each listed uniform jumps to a value chosen at
//!   random from its `VALUES`, all of them at once. A value listed twice is
//!   twice as likely.
//! - **`SMOOTH_TRANSITIONS`**: each family of uniforms has exactly one at 1
//!   and the rest at 0. A song change picks another member at random and
//!   fades to it.
//!
//! [`Transitions`] holds those values for one loaded scene. The app calls
//! [`Transitions::fire`] when it hears a song change (or the operator asks
//! for one) and [`Transitions::step`] once a frame; [`Transitions::values`]
//! is in [`SceneDef::transition_uniforms`] order, ready for the renderer.
//!
//! **As Synesthesia 1.25.4 does it** (measured on the T480, D703):
//!
//! - A hard transition draws from **all** its entries, the one it shows
//!   included, so a song change can leave it where it is (Synesthesia took
//!   0.1 three presses running). A family never re-picks the member that is
//!   on: ten presses never did, and a two-member family alternates.
//! - A family **fades exponentially**: every member moves toward its target
//!   (1 for the new member, 0 for the rest) with the time constant
//!   [`TAU_PER_DURATION`] times `DURATION`, 0.427 s at `DURATION` 1, and
//!   0.207 s with no `DURATION` ([`crate::scene::SMOOTH_DEFAULT_DURATION`]).
//!   Both were fitted to Synesthesia's frames to within 0.02. That the time
//!   constant scales with `DURATION` is checked at 1 only (Q33). A second
//!   change mid-fade turns the picture around without a jump; `DURATION` 0
//!   cuts.
//!
//! Before the first change a scene shows its first value and its first
//! family member, as Synesthesia does at every load. Nothing here
//! allocates after [`Transitions::new`].

use crate::scene::SceneDef;

/// A family's fade time constant per second of `DURATION`: Synesthesia's
/// fade at `DURATION` 1 is `1 - exp(-t / 0.427)` (D703).
pub const TAU_PER_DURATION: f32 = 0.427;

/// How close a fading member must come to its target to land on it, so a
/// finished fade is exactly one-hot.
const LANDED: f32 = 1.0 / 1024.0;

/// One hard transition's state.
#[derive(Debug, Clone)]
struct Hard {
    /// The uniform's index in the values.
    slot: usize,
    /// The values it chooses between, never empty.
    values: Vec<f32>,
    /// The entry it shows now.
    current: usize,
}

/// One smooth family's state.
#[derive(Debug, Clone, Copy)]
struct Smooth {
    /// The first member's index in the values.
    first: usize,
    /// How many members, at least one.
    len: usize,
    /// The family's `DURATION`, in seconds; `0` cuts.
    duration: f32,
    /// The member that is on, or fading in.
    on: usize,
}

/// The live transition uniforms of one scene.
#[derive(Debug, Clone)]
pub struct Transitions {
    values: Vec<f32>,
    hard: Vec<Hard>,
    smooth: Vec<Smooth>,
    /// xorshift64* state, never zero.
    rng: u64,
}

impl Transitions {
    /// The scene's transitions at their starting values. `seed` picks the
    /// sequence of looks; two scenes loaded with the same seed change alike.
    pub fn new(def: &SceneDef, seed: u64) -> Self {
        let values: Vec<f32> = def.transition_uniforms.iter().map(|t| t.initial).collect();
        let hard = def
            .hard_transitions
            .iter()
            .filter(|h| h.slot < values.len() && !h.values.is_empty())
            .map(|h| Hard {
                slot: h.slot,
                values: h.values.clone(),
                current: 0,
            })
            .collect();
        let smooth = def
            .smooth_transitions
            .iter()
            .filter(|s| s.len > 0 && s.first + s.len <= values.len())
            .map(|s| Smooth {
                first: s.first,
                len: s.len,
                duration: s.duration,
                on: 0,
            })
            .collect();
        Self {
            values,
            hard,
            smooth,
            // SplitMix64's increment keeps a zero seed off xorshift's one
            // fixed point.
            rng: (seed ^ 0x9e37_79b9_7f4a_7c15) | 1,
        }
    }

    /// The values, in [`SceneDef::transition_uniforms`] order.
    pub fn values(&self) -> &[f32] {
        &self.values
    }

    /// Whether a song change can change anything: some hard transition has
    /// two different values, or some family two members.
    pub fn can_change(&self) -> bool {
        self.hard
            .iter()
            .any(|h| h.values.iter().any(|v| h.values.first() != Some(v)))
            || self.smooth.iter().any(|s| s.len > 1)
    }

    /// A song change: every hard transition jumps to a random entry (maybe
    /// the one it is on) and every family starts fading to another member.
    pub fn fire(&mut self) {
        for index in 0..self.hard.len() {
            let len = self.hard[index].values.len();
            let next = (self.next_u64() % len.max(1) as u64) as usize;
            let hard = &mut self.hard[index];
            hard.current = next;
            if let (Some(value), Some(slot)) = (
                hard.values.get(next).copied(),
                self.values.get_mut(hard.slot),
            ) {
                *slot = value;
            }
        }
        for index in 0..self.smooth.len() {
            let family = self.smooth[index];
            self.smooth[index].on = self.other_than(family.on, family.len);
        }
        // A cut lands now, not on the next step.
        self.step(0.0);
    }

    /// Moves every crossfade on by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        for family in &self.smooth {
            let Some(members) = self.values.get_mut(family.first..family.first + family.len) else {
                continue;
            };
            let tau = family.duration * TAU_PER_DURATION;
            let share = if tau > 0.0 {
                1.0 - (-dt / tau).exp()
            } else {
                1.0
            };
            for (i, value) in members.iter_mut().enumerate() {
                let target = if i == family.on { 1.0 } else { 0.0 };
                *value += (target - *value) * share;
                if (target - *value).abs() < LANDED {
                    *value = target;
                }
            }
        }
    }

    /// A random index in `0..len` other than `current`; `current` itself
    /// when there is no other.
    fn other_than(&mut self, current: usize, len: usize) -> usize {
        if len < 2 {
            return current.min(len.saturating_sub(1));
        }
        // Skip over `current`: a uniform draw from the other `len - 1`.
        let draw = (self.next_u64() % (len as u64 - 1)) as usize;
        if draw >= current { draw + 1 } else { draw }
    }

    /// xorshift64*.
    fn next_u64(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn scene(json: &str) -> Result<SceneDef> {
        Ok(SceneDef::parse(json, "s")?)
    }

    const GLITCH: &str = r#"{
        "HARD_TRANSITIONS": [
            {"UNIFORM": "sizeTri", "VALUES": [90.0, 30.0, 200.0]},
            {"UNIFORM": "style", "VALUES": [2.0, 1.0, 0.0]}
        ],
        "SMOOTH_TRANSITIONS": [ {"UNIFORMS": ["c0", "c1", "c2", "c3"], "DURATION": 10} ]
    }"#;

    #[test]
    fn before_a_change_a_scene_shows_its_first_values() -> Result<()> {
        let transitions = Transitions::new(&scene(GLITCH)?, 7);
        assert_eq!(
            transitions.values(),
            &[90.0, 2.0, 1.0, 0.0, 0.0, 0.0],
            "first values and the first member on"
        );
        Ok(())
    }

    #[test]
    fn a_hard_transition_draws_from_every_entry_and_may_stay_put() -> Result<()> {
        // Synesthesia took 0.1 on three presses running (D703).
        let mut transitions = Transitions::new(&scene(GLITCH)?, 1);
        let (mut seen, mut stayed) = (Vec::new(), 0);
        for _ in 0..300 {
            let before = transitions.values()[0];
            transitions.fire();
            let after = transitions.values()[0];
            assert!(
                [90.0, 30.0, 200.0].contains(&after),
                "{after} is one of the listed values"
            );
            stayed += usize::from(before == after);
            if !seen.contains(&after) {
                seen.push(after);
            }
        }
        assert_eq!(seen.len(), 3, "every value comes up: {seen:?}");
        assert!(
            (60..140).contains(&stayed),
            "about one change in three keeps its value: {stayed} of 300"
        );
        Ok(())
    }

    #[test]
    fn a_value_listed_twice_is_twice_as_likely() -> Result<()> {
        let def = scene(r#"{ "HARD_TRANSITIONS": [ {"UNIFORM": "d", "VALUES": [2, 1, 1, 3]} ] }"#)?;
        let (mut ones, mut others) = (0, 0);
        for seed in 0..800 {
            let mut transitions = Transitions::new(&def, seed);
            transitions.fire();
            match transitions.values()[0] {
                1.0 => ones += 1,
                2.0 | 3.0 => others += 1,
                other => return Err(anyhow::anyhow!("{other} is not a listed value")),
            }
        }
        assert!(
            (320..480).contains(&ones) && (320..480).contains(&others),
            "`1` half the time, `2` and `3` the other half: {ones} and {others}"
        );
        let same = scene(r#"{ "HARD_TRANSITIONS": [ {"UNIFORM": "d", "VALUES": [3, 3]} ] }"#)?;
        assert!(
            !Transitions::new(&same, 1).can_change(),
            "one value listed twice has nothing to change to"
        );
        Ok(())
    }

    #[test]
    fn a_family_never_repicks_the_member_that_is_on() -> Result<()> {
        let mut transitions = Transitions::new(&scene(GLITCH)?, 3);
        for _ in 0..100 {
            let on = transitions.values()[2..6].iter().position(|&v| v == 1.0);
            transitions.fire();
            transitions.step(100.0);
            let next = transitions.values()[2..6].iter().position(|&v| v == 1.0);
            assert!(next.is_some(), "a member lands: {:?}", transitions.values());
            assert_ne!(on, next, "the family moved to another member");
        }
        Ok(())
    }

    /// The incoming member of a two-member family `t` seconds into a fade.
    fn incoming_after(json: &str, t: f32) -> Result<f32> {
        let mut transitions = Transitions::new(&scene(json)?, 9);
        transitions.fire();
        // Steps of a sixtieth, as a frame loop takes them.
        let frames = (t * 60.0).round() as usize;
        for _ in 0..frames {
            transitions.step(1.0 / 60.0);
        }
        Ok(transitions.values()[1])
    }

    #[test]
    fn a_family_fades_as_synesthesias_frames_do() -> Result<()> {
        // Samples of the T480's capture `transitions-press-03` (D703): the
        // incoming member, in seconds after the press.
        let one = r#"{ "SMOOTH_TRANSITIONS": [ {"UNIFORMS": ["a", "b"], "DURATION": 1} ] }"#;
        let none = r#"{ "SMOOTH_TRANSITIONS": [ {"UNIFORMS": ["a", "b"]} ] }"#;
        for (t, measured_one, measured_none) in [
            (0.122_f32, 0.239_f32, 0.435_f32),
            (0.255, 0.455, 0.714),
            (0.494, 0.698, 0.914),
            (0.780, 0.843, 0.980),
        ] {
            let (ours_one, ours_none) = (incoming_after(one, t)?, incoming_after(none, t)?);
            assert!(
                (ours_one - measured_one).abs() < 0.03,
                "DURATION 1 at {t} s: {ours_one} against {measured_one}"
            );
            assert!(
                (ours_none - measured_none).abs() < 0.03,
                "no DURATION at {t} s: {ours_none} against {measured_none}"
            );
        }
        assert_eq!(
            incoming_after(one, 5.0)?,
            1.0,
            "a finished fade lands exactly"
        );
        Ok(())
    }

    #[test]
    fn a_change_mid_fade_turns_around_without_a_jump() -> Result<()> {
        let def =
            scene(r#"{ "SMOOTH_TRANSITIONS": [ {"UNIFORMS": ["a", "b"], "DURATION": 2} ] }"#)?;
        let mut transitions = Transitions::new(&def, 9);
        transitions.fire();
        transitions.step(0.5);
        let midway = transitions.values().to_vec();
        assert!(
            midway[1] > 0.3 && midway[1] < 0.6,
            "part of the way to b: {midway:?}"
        );
        transitions.fire();
        assert_eq!(
            transitions.values(),
            &midway[..],
            "no jump at the second change"
        );
        transitions.step(10.0);
        assert_eq!(transitions.values(), &[1.0, 0.0], "back to a");
        Ok(())
    }

    #[test]
    fn a_zero_duration_cuts() -> Result<()> {
        let def =
            scene(r#"{ "SMOOTH_TRANSITIONS": [ {"UNIFORMS": ["a", "b"], "DURATION": 0} ] }"#)?;
        let mut transitions = Transitions::new(&def, 2);
        transitions.fire();
        assert_eq!(
            transitions.values(),
            &[0.0, 1.0],
            "a cut lands at the change"
        );
        Ok(())
    }

    #[test]
    fn a_scene_with_nothing_to_choose_does_not_change() -> Result<()> {
        let def = scene(
            r#"{ "HARD_TRANSITIONS": [ {"UNIFORM": "a", "VALUES": [4]}, {"UNIFORM": "b", "VALUES": []} ],
                 "SMOOTH_TRANSITIONS": [ {"UNIFORMS": ["c"]} ] }"#,
        )?;
        let mut transitions = Transitions::new(&def, 4);
        assert!(!transitions.can_change(), "one value and one member each");
        transitions.fire();
        transitions.step(10.0);
        assert_eq!(transitions.values(), &[4.0, 0.0, 1.0], "unchanged");
        assert!(
            Transitions::new(&scene(GLITCH)?, 4).can_change(),
            "glitch has choices"
        );
        Ok(())
    }

    #[test]
    fn the_same_seed_gives_the_same_looks() -> Result<()> {
        let def = scene(GLITCH)?;
        let mut a = Transitions::new(&def, 11);
        let mut b = Transitions::new(&def, 11);
        for _ in 0..20 {
            a.fire();
            b.fire();
            a.step(1.0);
            b.step(1.0);
            assert_eq!(a.values(), b.values(), "same seed, same sequence");
        }
        Ok(())
    }
}

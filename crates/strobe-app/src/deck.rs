// ============================================================================
// Module:       strobe_app::deck
// Description:  The second live slot's fader (U-32): how far the staged
//               scene is mixed into the output, and the Take that drives it
//               over the manual change length.
//
// Dependencies: strobe-gfx (Blend); crate::fade
// ============================================================================

//! The staged deck's mix (U-32, D974).
//!
//! A scene staged in the browser's preview is the *next* look. The deck is
//! the one number that says how much of it the output shows: 0 is the live
//! scene alone, 1 is the staged scene alone, and the compositor mixes the
//! two in between, as it does for a playlist's transition. The number is
//! moved by the fader, or by a Take, which runs it from where it is to 1
//! over the manual change length. Reaching 1 commits: the staged scene is
//! the live one.
//!
//! This is only the arithmetic. The app owns the sessions and draws; what
//! it asks of this is "how far now" and "is it done".

use crate::fade::{self, ManualChange};
use strobe_gfx::Blend;

/// The mix between the live scene and the staged one.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Deck {
    /// 0 live, 1 staged.
    mix: f32,
    /// Mix per second while a Take runs.
    rate: Option<f32>,
}

impl Deck {
    /// The mix now, 0 to 1.
    pub const fn mix(self) -> f32 {
        self.mix
    }

    /// Whether any of the staged scene is on the output.
    pub fn mixing(self) -> bool {
        self.mix > 0.0
    }

    /// Whether a Take is running the fader.
    pub const fn taking(self) -> bool {
        self.rate.is_some()
    }

    /// The fader moved by hand to `value`. A number that is not one is
    /// the live scene; a Take in progress gives way.
    pub fn set(&mut self, value: f32) {
        self.rate = None;
        self.mix = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Takes the staged scene: run from the mix now to 1 over `seconds`
    /// (the whole length, so a fader already half way finishes in half
    /// of it). No length is a cut, which is done at the next step.
    pub fn take(&mut self, seconds: f32) {
        if seconds.is_finite() && seconds > f32::EPSILON {
            self.rate = Some(1.0 / seconds);
        } else {
            self.rate = None;
            self.mix = 1.0;
        }
    }

    /// Back to the live scene alone.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Advances a Take by `dt` seconds. True when the mix is at 1, from the
    /// fader or from a Take: the staged scene is to be committed.
    pub fn step(&mut self, dt: f32) -> bool {
        if let Some(rate) = self.rate {
            let step = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
            self.mix = (self.mix + rate * step).min(1.0);
        }
        self.mix >= 1.0
    }
}

/// The blend the fader mixes with: the manual change setting's own, and a
/// crossfade when that is a cut (a fader that cut would not be one).
pub const fn blend(change: ManualChange) -> Blend {
    match change.blend() {
        Some(blend) => blend,
        None => Blend::Crossfade,
    }
}

/// How long a Take runs: the manual change length, or none when the
/// setting is a cut (the staged scene replaces the live one at once).
pub fn take_seconds(change: ManualChange, seconds: f32) -> f32 {
    match change {
        ManualChange::Cut => 0.0,
        ManualChange::Crossfade | ManualChange::FadeThroughBlack => fade::clean_seconds(seconds),
    }
}

/// What stands in the way of the fader, gathered by the app.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Situation {
    /// A scene is staged.
    pub staged: bool,
    /// A scene is live.
    pub live: bool,
    /// A playlist is loaded but has not begun (its first compile): its
    /// picture is not there to mix with. A playing one does not stand in the
    /// way (U-33, D975), nor does one compiling what an edit added while its
    /// scene goes on (D1141).
    pub show_waiting: bool,
    /// A hand load's fade or a compile is in progress.
    pub changing: bool,
}

/// Whether the fader can mix now, and if not why: the one rule the strip,
/// a mapped controller and the OSC address all answer to (D974).
pub fn availability(now: Situation) -> Result<(), &'static str> {
    if !now.staged {
        Err("Nothing is staged.")
    } else if !now.live {
        Err("Nothing is live yet. Take loads it.")
    } else if now.show_waiting {
        Err("The playlist is still loading.")
    } else if now.changing {
        Err("A change is under way.")
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fader_is_off_while_a_playlist_is_loading_and_otherwise_needs_two_scenes() {
        let ready = Situation {
            staged: true,
            live: true,
            show_waiting: false,
            changing: false,
        };
        assert_eq!(
            availability(ready),
            Ok(()),
            "a staged scene over a live one"
        );
        assert_eq!(
            availability(Situation {
                show_waiting: false,
                ..ready
            }),
            Ok(()),
            "a playlist that is playing does not stand in the way (U-33)"
        );
        for (now, what) in [
            (
                Situation {
                    show_waiting: true,
                    ..ready
                },
                "a playlist still loading",
            ),
            (
                Situation {
                    staged: false,
                    ..ready
                },
                "nothing staged",
            ),
            (
                Situation {
                    live: false,
                    ..ready
                },
                "nothing live",
            ),
            (
                Situation {
                    changing: true,
                    ..ready
                },
                "a change",
            ),
        ] {
            assert!(availability(now).is_err(), "{what} turns the fader off");
        }
    }

    #[test]
    fn the_fader_clamps_and_a_nonsense_value_is_the_live_scene() {
        let mut deck = Deck::default();
        deck.set(0.4);
        assert!((deck.mix() - 0.4).abs() < 1e-6, "in range is kept");
        deck.set(7.0);
        assert!((deck.mix() - 1.0).abs() < 1e-6, "above is the staged scene");
        deck.set(f32::NAN);
        assert!(deck.mix() == 0.0 && !deck.mixing(), "nonsense is live");
    }

    #[test]
    fn a_take_runs_the_mix_to_one_over_its_length_and_says_when_done() {
        let mut deck = Deck::default();
        deck.take(2.0);
        assert!(deck.taking(), "a take is running");
        assert!(!deck.step(1.0), "half way is not done");
        assert!((deck.mix() - 0.5).abs() < 1e-6, "half way: {}", deck.mix());
        assert!(deck.step(1.5), "past the end is done");
        assert!((deck.mix() - 1.0).abs() < 1e-6, "it stops at one");
    }

    #[test]
    fn a_take_from_a_half_way_fader_finishes_in_half_the_time() {
        let mut deck = Deck::default();
        deck.set(0.5);
        deck.take(2.0);
        assert!(!deck.step(0.9), "0.9 s of the 1 s left");
        assert!(deck.step(0.2), "and then it is done");
    }

    #[test]
    fn a_take_with_no_length_is_a_cut() {
        let mut deck = Deck::default();
        deck.take(0.0);
        assert!(deck.step(0.0), "done without a frame passing");
    }

    #[test]
    fn the_hand_on_the_fader_stops_a_take() {
        let mut deck = Deck::default();
        deck.take(2.0);
        deck.step(0.5);
        deck.set(0.1);
        assert!(!deck.taking(), "the take gave way");
        assert!(!deck.step(5.0), "and time no longer moves the fader");
        assert!(
            (deck.mix() - 0.1).abs() < 1e-6,
            "it stayed where it was put"
        );
    }

    #[test]
    fn the_fader_mixes_with_the_manual_blend_and_a_cut_setting_crossfades() {
        assert_eq!(blend(ManualChange::Cut), Blend::Crossfade, "a cut");
        assert_eq!(
            blend(ManualChange::Crossfade),
            Blend::Crossfade,
            "crossfade"
        );
        assert_eq!(
            blend(ManualChange::FadeThroughBlack),
            Blend::FadeThroughBlack,
            "fade through black"
        );
        assert!(
            take_seconds(ManualChange::Cut, 3.0) == 0.0,
            "a cut takes no time"
        );
        assert!(
            (take_seconds(ManualChange::Crossfade, 3.0) - 3.0).abs() < 1e-6,
            "a crossfade takes the length"
        );
    }
}

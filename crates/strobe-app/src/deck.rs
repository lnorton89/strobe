// ============================================================================
// Module:       strobe_app::deck
// Description:  The second live slot's fader (U-32): how far the staged
//               scene is mixed into the output, and the Take that drives it
//               over the manual change length.
//
// Dependencies: strobe-gfx (Blend, Layer), strobe-io (Pick); crate::fade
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
//! That is the Mix mode. In the others ([`DeckMode`], D1325) the staged
//! scene is laid over the live one: the fader is how much of the layer
//! shows, 1 is all of it over a live scene that still plays, and only a Take
//! commits, by replacing the layered picture with the staged scene (D1326).
//!
//! This is only the arithmetic. The app owns the sessions and draws; what
//! it asks of this is "how far now" and "is it done".

use crate::fade::{self, ManualChange};
use strobe_gfx::{Blend, Layer};

/// How the staged scene is laid over the live one (D1325).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeckMode {
    /// The fader goes from one scene to the other (U-32).
    #[default]
    Mix,
    /// The staged scene lightens the live one and never clips.
    Screen,
    /// The staged scene's light on top of the live one's.
    Add,
    /// The staged scene darkens and tints the live one.
    Multiply,
    /// The live scene shows where the staged one is bright.
    Mask,
}

impl DeckMode {
    /// Every mode, in the order the picker lists them and a mapped fader
    /// runs through them.
    pub const ALL: [Self; 5] = [
        Self::Mix,
        Self::Screen,
        Self::Add,
        Self::Multiply,
        Self::Mask,
    ];

    /// The key it is saved under.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Mix => "mix",
            Self::Screen => "screen",
            Self::Add => "add",
            Self::Multiply => "multiply",
            Self::Mask => "mask",
        }
    }

    /// The mode saved under `key`.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.key() == key)
    }

    /// What the picker calls it.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Mix => "Mix",
            Self::Screen => "Screen",
            Self::Add => "Add",
            Self::Multiply => "Multiply",
            Self::Mask => "Mask",
        }
    }

    /// The compositor's layer for it; `None` for Mix, which is a blend
    /// between two scenes and not one laid over the other.
    pub const fn layer(self) -> Option<Layer> {
        match self {
            Self::Mix => None,
            Self::Screen => Some(Layer::Screen),
            Self::Add => Some(Layer::Add),
            Self::Multiply => Some(Layer::Multiply),
            Self::Mask => Some(Layer::Mask),
        }
    }

    /// Where it is in [`Self::ALL`].
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|mode| *mode == self)
            .unwrap_or_default()
    }

    /// The mode a controller picked, from this one.
    pub fn picked(self, pick: strobe_io::Pick) -> Self {
        Self::ALL
            .get(pick.index(self.index(), Self::ALL.len()))
            .copied()
            .unwrap_or(self)
    }

    /// Its place along the modes, 0 to 1, for a controller that shows it.
    pub fn position(self) -> f32 {
        self.index() as f32 / (Self::ALL.len() - 1) as f32
    }
}

/// The mix between the live scene and the staged one.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Deck {
    /// The fader: 0 live, 1 staged (in Mix) or the whole layer (otherwise).
    fader: f32,
    /// How far a Take has gone from the layered picture to the staged scene
    /// alone. Always 0 in Mix, whose Take runs the fader.
    taken: f32,
    /// How much of a Take passes in a second, while one runs.
    rate: Option<f32>,
    /// The staged scene was asked for whole: the fader was put at 1 in Mix,
    /// or a Take got there.
    whole: bool,
}

impl Deck {
    /// Where the fader stands, 0 to 1. A Take in a layered mode shows as the
    /// fader on its way to 1, where the Take leaves it.
    pub const fn mix(self) -> f32 {
        self.fader.max(self.taken)
    }

    /// How much of the layer is laid over the live scene.
    pub const fn amount(self) -> f32 {
        self.fader
    }

    /// How far the staged scene has replaced the layered picture.
    pub const fn taken(self) -> f32 {
        self.taken
    }

    /// Whether any of the staged scene is on the output.
    pub fn mixing(self) -> bool {
        self.mix() > 0.0
    }

    /// Whether a Take is running the fader.
    pub const fn taking(self) -> bool {
        self.rate.is_some()
    }

    /// Whether the staged scene alone is the output, as it was asked to be.
    pub const fn whole(self) -> bool {
        self.whole
    }

    /// The fader moved by hand to `value`. A number that is not one is
    /// the live scene; a Take in progress gives way. In a layered mode what
    /// a Take had replaced goes back with the fader, so the picture does not
    /// jump and 0 is still the live scene (D1326).
    pub fn set(&mut self, value: f32, mode: DeckMode) {
        self.rate = None;
        self.fader = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if mode == DeckMode::Mix {
            self.taken = 0.0;
            self.whole = self.fader >= 1.0;
        } else {
            self.taken = self.taken.min(self.fader);
            self.whole = self.taken >= 1.0;
        }
    }

    /// The mode was changed: the picture is the new mode's at the fader as
    /// it stands. A fader at 1 is not a request for the staged scene here,
    /// so stepping through the modes never takes it (D1326).
    pub fn mode_changed(&mut self) {
        self.rate = None;
        self.taken = 0.0;
        self.whole = false;
    }

    /// Takes the staged scene over `seconds`. In Mix the fader runs from
    /// where it is to 1 (the whole length, so a fader already half way
    /// finishes in half of it); in a layered mode the staged scene replaces
    /// the layered picture. No length is a cut, which is done at the next
    /// step.
    pub fn take(&mut self, seconds: f32, mode: DeckMode) {
        if seconds.is_finite() && seconds > f32::EPSILON {
            self.rate = Some(1.0 / seconds);
        } else {
            self.rate = None;
            self.finish(mode);
        }
    }

    /// The end of a Take.
    fn finish(&mut self, mode: DeckMode) {
        self.fader = 1.0;
        self.taken = if mode == DeckMode::Mix { 0.0 } else { 1.0 };
        self.whole = true;
    }

    /// Back to the live scene alone.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Advances a Take by `dt` seconds. True when the staged scene is all of
    /// the output and was asked to be, by the fader in Mix or by a Take: it
    /// is to be committed.
    pub fn step(&mut self, dt: f32, mode: DeckMode) -> bool {
        if let Some(rate) = self.rate {
            let step = rate * if dt.is_finite() { dt.max(0.0) } else { 0.0 };
            let end = if mode == DeckMode::Mix {
                self.fader = (self.fader + step).min(1.0);
                self.fader
            } else {
                self.taken = (self.taken + step).min(1.0);
                self.taken
            };
            if end >= 1.0 {
                self.finish(mode);
            }
        }
        self.whole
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
        deck.set(0.4, DeckMode::Mix);
        assert!((deck.mix() - 0.4).abs() < 1e-6, "in range is kept");
        deck.set(7.0, DeckMode::Mix);
        assert!((deck.mix() - 1.0).abs() < 1e-6, "above is the staged scene");
        deck.set(f32::NAN, DeckMode::Mix);
        assert!(deck.mix() == 0.0 && !deck.mixing(), "nonsense is live");
    }

    #[test]
    fn a_take_runs_the_mix_to_one_over_its_length_and_says_when_done() {
        let mut deck = Deck::default();
        deck.take(2.0, DeckMode::Mix);
        assert!(deck.taking(), "a take is running");
        assert!(!deck.step(1.0, DeckMode::Mix), "half way is not done");
        assert!((deck.mix() - 0.5).abs() < 1e-6, "half way: {}", deck.mix());
        assert!(deck.step(1.5, DeckMode::Mix), "past the end is done");
        assert!((deck.mix() - 1.0).abs() < 1e-6, "it stops at one");
    }

    #[test]
    fn a_take_from_a_half_way_fader_finishes_in_half_the_time() {
        let mut deck = Deck::default();
        deck.set(0.5, DeckMode::Mix);
        deck.take(2.0, DeckMode::Mix);
        assert!(!deck.step(0.9, DeckMode::Mix), "0.9 s of the 1 s left");
        assert!(deck.step(0.2, DeckMode::Mix), "and then it is done");
    }

    #[test]
    fn a_take_with_no_length_is_a_cut() {
        let mut deck = Deck::default();
        deck.take(0.0, DeckMode::Mix);
        assert!(
            deck.step(0.0, DeckMode::Mix),
            "done without a frame passing"
        );
    }

    #[test]
    fn the_hand_on_the_fader_stops_a_take() {
        let mut deck = Deck::default();
        deck.take(2.0, DeckMode::Mix);
        deck.step(0.5, DeckMode::Mix);
        deck.set(0.1, DeckMode::Mix);
        assert!(!deck.taking(), "the take gave way");
        assert!(
            !deck.step(5.0, DeckMode::Mix),
            "and time no longer moves the fader"
        );
        assert!(
            (deck.mix() - 0.1).abs() < 1e-6,
            "it stayed where it was put"
        );
    }

    #[test]
    fn a_layer_at_full_is_held_and_only_a_take_commits_it() {
        for mode in DeckMode::ALL.into_iter().filter(|m| m.layer().is_some()) {
            let mut deck = Deck::default();
            deck.set(1.0, mode);
            assert!(!deck.step(1.0, mode), "{mode:?}: full is the whole layer");
            assert!(deck.taken() == 0.0, "{mode:?}: and nothing is taken");
            deck.set(0.5, mode);
            deck.take(2.0, mode);
            assert!(!deck.step(1.0, mode), "{mode:?}: half way");
            assert!(
                (deck.amount() - 0.5).abs() < 1e-6 && (deck.taken() - 0.5).abs() < 1e-6,
                "{mode:?}: the layer stays while the staged scene replaces it: {deck:?}"
            );
            assert!(deck.step(1.0, mode), "{mode:?}: the take is done");
            assert!(
                (deck.mix() - 1.0).abs() < 1e-6,
                "{mode:?}: with the fader at 1"
            );
        }
    }

    #[test]
    fn a_held_take_goes_back_with_the_fader_without_a_jump() {
        // Over a playlist the staged scene is held at 1 (D977); the hand
        // then brings the fader down.
        let mode = DeckMode::Multiply;
        let mut deck = Deck::default();
        deck.take(0.0, mode);
        assert!(deck.step(0.0, mode), "a cut is done at once");
        deck.set(1.0, mode);
        assert!(deck.step(0.1, mode), "held");
        deck.set(0.99, mode);
        assert!(
            (deck.taken() - 0.99).abs() < 1e-6 && !deck.step(0.1, mode),
            "a touch of the fader is a touch of the picture: {deck:?}"
        );
        deck.set(0.0, mode);
        assert!(!deck.mixing(), "0 is the live scene alone");
        deck.set(0.7, mode);
        assert!(deck.taken() == 0.0, "and up again is the layer alone");
    }

    #[test]
    fn stepping_through_the_modes_with_the_fader_up_never_takes_the_scene() {
        let mut deck = Deck::default();
        let mut mode = DeckMode::Screen;
        deck.set(1.0, mode);
        for _ in 0..DeckMode::ALL.len() {
            mode = mode.picked(strobe_io::Pick::Step(1));
            deck.mode_changed();
            assert!(!deck.step(0.1, mode), "{mode:?} was only looked at");
            assert!(deck.mixing(), "{mode:?}: and the fader stayed up");
        }
        assert_eq!(mode, DeckMode::Screen, "five steps go round the five");
        mode = DeckMode::Mix;
        deck.mode_changed();
        deck.take(2.0, mode);
        assert!(deck.step(0.0, mode), "a take from there is done at once");
    }

    #[test]
    fn a_mode_round_trips_its_key_and_its_place() {
        for mode in DeckMode::ALL {
            assert_eq!(DeckMode::from_key(mode.key()), Some(mode), "{mode:?}");
            let at = strobe_io::Pick::At((mode.position() * f32::from(u16::MAX)).round() as u16);
            assert_eq!(
                DeckMode::Mix.picked(at),
                mode,
                "{mode:?}: the place it is shown at picks it"
            );
        }
        assert_eq!(DeckMode::from_key("dissolve"), None, "an unknown key");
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

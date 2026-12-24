// ============================================================================
// Module:       strobe_io::gamepad
// Description:  Game controllers as data: the sticks, triggers and buttons a
//               mapping can name, what a pad says, and the dead zone.
//
// Dependencies: serde
// ============================================================================

//! Game controllers (D1320 to D1324).
//!
//! A pad's parts are named by **where they are**, not by what is printed on
//! them: the bottom face button is [`PadButton::South`] on every pad, which
//! an Xbox pad calls A, a PlayStation pad Cross and a Switch pad B. A mapping
//! made on one pad then sits under the same thumb on another.
//!
//! Sticks and triggers are axes. A stick axis runs `-1..=1` with 0 at rest
//! (right and up are positive), a trigger `0..=1`. Both are **sprung**: let
//! go, they go back to rest by themselves. That is what makes them unlike a
//! fader, and why a stick moves a control by [`AxisMode::Rate`] unless told
//! otherwise (D1322).
//!
//! Nothing here touches a device; the worker that does is `pad_worker`.

use serde::{Deserialize, Serialize};

/// A stick's direction or a trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PadAxis {
    /// The left stick, left to right.
    LeftX,
    /// The left stick, down to up.
    LeftY,
    /// The right stick, left to right.
    RightX,
    /// The right stick, down to up.
    RightY,
    /// The left trigger (LT, L2, ZL).
    LeftTrigger,
    /// The right trigger (RT, R2, ZR).
    RightTrigger,
}

impl PadAxis {
    /// Every axis.
    pub const ALL: [Self; 6] = [
        Self::LeftX,
        Self::LeftY,
        Self::RightX,
        Self::RightY,
        Self::LeftTrigger,
        Self::RightTrigger,
    ];

    /// Whether this is a stick's axis, which rests in the middle of its
    /// travel; a trigger rests at one end.
    pub fn is_stick(self) -> bool {
        match self {
            Self::LeftX | Self::LeftY | Self::RightX | Self::RightY => true,
            Self::LeftTrigger | Self::RightTrigger => false,
        }
    }

    /// Both axes of the stick this is one of, across then up; `None` for a
    /// trigger.
    pub fn stick(self) -> Option<[Self; 2]> {
        match self {
            Self::LeftX | Self::LeftY => Some([Self::LeftX, Self::LeftY]),
            Self::RightX | Self::RightY => Some([Self::RightX, Self::RightY]),
            Self::LeftTrigger | Self::RightTrigger => None,
        }
    }

    /// How this axis drives a control unless its mapping says otherwise
    /// (D1322).
    pub fn default_mode(self) -> AxisMode {
        if self.is_stick() {
            AxisMode::Rate
        } else {
            AxisMode::Position
        }
    }

    /// The dead zone unless its mapping says otherwise. A stick seldom rests
    /// exactly at its middle; a trigger rests against a stop.
    pub fn default_dead_zone(self) -> f32 {
        if self.is_stick() { 0.15 } else { 0.05 }
    }

    /// The full name: `Left stick X`.
    pub fn label(self) -> &'static str {
        match self {
            Self::LeftX => "Left stick X",
            Self::LeftY => "Left stick Y",
            Self::RightX => "Right stick X",
            Self::RightY => "Right stick Y",
            Self::LeftTrigger => "Left trigger",
            Self::RightTrigger => "Right trigger",
        }
    }

    /// The shortest name, for the mark on a control's row.
    pub fn tag(self) -> &'static str {
        match self {
            Self::LeftX => "LS X",
            Self::LeftY => "LS Y",
            Self::RightX => "RS X",
            Self::RightY => "RS Y",
            Self::LeftTrigger => "LT",
            Self::RightTrigger => "RT",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::LeftX => 0,
            Self::LeftY => 1,
            Self::RightX => 2,
            Self::RightY => 3,
            Self::LeftTrigger => 4,
            Self::RightTrigger => 5,
        }
    }
}

/// A button, by where it is on the pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PadButton {
    /// The bottom face button: A, Cross, or a Switch pad's B.
    South,
    /// The right face button: B, Circle, or a Switch pad's A.
    East,
    /// The left face button: X, Square, or a Switch pad's Y.
    West,
    /// The top face button: Y, Triangle, or a Switch pad's X.
    North,
    /// LB, L1, L.
    LeftShoulder,
    /// RB, R1, R.
    RightShoulder,
    /// The left stick pressed in.
    LeftStick,
    /// The right stick pressed in.
    RightStick,
    /// View, Create, Share, minus.
    Select,
    /// Menu, Options, plus.
    Start,
    /// The maker's button: Xbox, PS, Home. Windows often keeps it.
    Guide,
    /// The D-pad, up.
    DPadUp,
    /// The D-pad, down.
    DPadDown,
    /// The D-pad, left.
    DPadLeft,
    /// The D-pad, right.
    DPadRight,
}

impl PadButton {
    /// Every button.
    pub const ALL: [Self; 15] = [
        Self::South,
        Self::East,
        Self::West,
        Self::North,
        Self::LeftShoulder,
        Self::RightShoulder,
        Self::LeftStick,
        Self::RightStick,
        Self::Select,
        Self::Start,
        Self::Guide,
        Self::DPadUp,
        Self::DPadDown,
        Self::DPadLeft,
        Self::DPadRight,
    ];

    /// The full name, with what the common pads print on it.
    pub fn label(self) -> &'static str {
        match self {
            Self::South => "South button (A, Cross)",
            Self::East => "East button (B, Circle)",
            Self::West => "West button (X, Square)",
            Self::North => "North button (Y, Triangle)",
            Self::LeftShoulder => "Left shoulder",
            Self::RightShoulder => "Right shoulder",
            Self::LeftStick => "Left stick press",
            Self::RightStick => "Right stick press",
            Self::Select => "Select (View, Share)",
            Self::Start => "Start (Menu, Options)",
            Self::Guide => "Guide button",
            Self::DPadUp => "D-pad up",
            Self::DPadDown => "D-pad down",
            Self::DPadLeft => "D-pad left",
            Self::DPadRight => "D-pad right",
        }
    }

    /// The shortest name, for the mark on a control's row.
    pub fn tag(self) -> &'static str {
        match self {
            Self::South => "South",
            Self::East => "East",
            Self::West => "West",
            Self::North => "North",
            Self::LeftShoulder => "LB",
            Self::RightShoulder => "RB",
            Self::LeftStick => "LS",
            Self::RightStick => "RS",
            Self::Select => "Select",
            Self::Start => "Start",
            Self::Guide => "Guide",
            Self::DPadUp => "Up",
            Self::DPadDown => "Down",
            Self::DPadLeft => "Left",
            Self::DPadRight => "Right",
        }
    }
}

/// One thing a pad said.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PadMessage {
    /// A stick or a trigger is here now, before any dead zone but the
    /// worker's own small one ([`REST`]).
    Axis {
        /// Which.
        axis: PadAxis,
        /// `-1..=1` for a stick, `0..=1` for a trigger.
        value: f32,
    },
    /// A button went down or up.
    Button {
        /// Which.
        button: PadButton,
        /// It is down.
        down: bool,
    },
}

impl PadMessage {
    /// One line for the activity monitor.
    pub fn describe(&self) -> String {
        match self {
            Self::Axis { axis, value } => format!("{} {value:.2}", axis.label()),
            Self::Button { button, down } => {
                format!("{} {}", button.label(), if *down { "down" } else { "up" })
            }
        }
    }
}

/// How a stick or a trigger drives a control that has a position (D1322).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisMode {
    /// Pushing moves the control, further pushed the faster, and letting go
    /// leaves it where it is.
    Rate,
    /// The control is where the stick or trigger is, so letting go takes it
    /// back.
    Position,
}

impl AxisMode {
    /// Every mode, for a picker.
    pub const ALL: [Self; 2] = [Self::Rate, Self::Position];

    /// The mode's label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Rate => "Push to move",
            Self::Position => "Follow position",
        }
    }
}

/// How much of a control's reach a second of full push covers.
pub const DEFAULT_SPEED: f32 = 0.5;

/// The fastest a push can be set to move a control, reaches a second.
pub const MAX_SPEED: f32 = 4.0;

/// The largest dead zone a mapping can have.
pub const MAX_DEAD_ZONE: f32 = 0.9;

/// Travel at which an axis counts as all the way. Many sticks stop a little
/// short of 1, and a control would otherwise never reach its end.
const FULL: f32 = 0.95;

/// `raw` with the middle `zone` of its travel taken as rest and the rest
/// stretched over the whole, so the push starts from nothing at the edge of
/// the zone instead of jumping there. NaN is rest.
pub fn dead_zone(raw: f32, zone: f32) -> f32 {
    let zone = if zone.is_finite() {
        zone.clamp(0.0, MAX_DEAD_ZONE)
    } else {
        0.0
    };
    let travel = raw.abs();
    // Written so that NaN is rest too.
    if travel > zone {
        ((travel - zone) / (FULL - zone)).min(1.0).copysign(raw)
    } else {
        0.0
    }
}

/// Raw travel the worker itself takes as rest, so a stick lying on the desk
/// sends nothing at all.
pub const REST: f32 = 0.06;

/// The smallest change of an axis that is passed on.
const STEP: f32 = 1.0 / 256.0;

/// What one pad is doing, as it was last passed on. It keeps noise from
/// becoming messages, and knows what to let go of when the pad goes away.
#[derive(Clone, Copy, Debug, Default)]
pub struct Held {
    axes: [f32; PadAxis::ALL.len()],
    /// One bit for each button of [`PadButton::ALL`].
    buttons: u16,
}

impl Held {
    /// The axis is at `raw`: the message to pass on, or `None` when it has
    /// not moved enough to matter.
    pub fn axis(&mut self, axis: PadAxis, raw: f32) -> Option<PadMessage> {
        let low = if axis.is_stick() { -1.0 } else { 0.0 };
        let value = if raw.abs() > REST {
            raw.clamp(low, 1.0)
        } else {
            0.0
        };
        let last = self.axes.get_mut(axis.index())?;
        // The ends and rest always arrive exactly, whatever the step.
        let exact = value == 0.0 || value.abs() == 1.0;
        if value == *last || (!exact && (value - *last).abs() < STEP) {
            return None;
        }
        *last = value;
        Some(PadMessage::Axis { axis, value })
    }

    /// The button is `down`: the message to pass on, or `None` when it
    /// already was.
    pub fn button(&mut self, button: PadButton, down: bool) -> Option<PadMessage> {
        let place = PadButton::ALL.iter().position(|b| *b == button)?;
        let bit = 1_u16 << place;
        if (self.buttons & bit != 0) == down {
            return None;
        }
        self.buttons ^= bit;
        Some(PadMessage::Button { button, down })
    }

    /// Lets go of everything: the message for each stick or trigger off its
    /// rest and each button down. Unlike a fader's cable, a pad's is pulled
    /// with the springs still in it: what it was pushing stops (D1323).
    pub fn release(&mut self, mut each: impl FnMut(PadMessage)) {
        for axis in PadAxis::ALL {
            if let Some(message) = self.axis(axis, 0.0) {
                each(message);
            }
        }
        for button in PadButton::ALL {
            if let Some(message) = self.button(button, false) {
                each(message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dead_zone_is_rest_and_the_travel_beyond_it_is_continuous() {
        for raw in [0.0, 0.1, -0.1, 0.15, -0.15, f32::NAN] {
            assert_eq!(dead_zone(raw, 0.15), 0.0, "{raw} is rest");
        }
        let just_out = dead_zone(0.16, 0.15);
        assert!(just_out > 0.0 && just_out < 0.02, "no jump: {just_out}");
        assert_eq!(dead_zone(-0.5, 0.15), -dead_zone(0.5, 0.15), "symmetric");
        assert_eq!(dead_zone(0.96, 0.15), 1.0, "a worn stick reaches the end");
        assert_eq!(dead_zone(-1.0, 0.15), -1.0, "and the other one");
        assert_eq!(dead_zone(1.0, 5.0), 1.0, "a silly zone from a file");
        assert_eq!(dead_zone(0.5, f32::NAN), 0.5 / FULL, "and a broken one");
    }

    #[test]
    fn a_stick_lying_still_says_nothing() {
        let mut held = Held::default();
        for noise in [0.01, -0.02, 0.05, -0.05, 0.0] {
            assert_eq!(held.axis(PadAxis::LeftX, noise), None, "{noise}");
        }
        assert!(held.axis(PadAxis::LeftX, 0.5).is_some(), "a push does");
        assert_eq!(held.axis(PadAxis::LeftX, 0.501), None, "a tremble does not");
        assert_eq!(
            held.axis(PadAxis::LeftX, 0.03),
            Some(PadMessage::Axis {
                axis: PadAxis::LeftX,
                value: 0.0
            }),
            "letting go arrives as exactly nothing"
        );
        assert_eq!(
            held.axis(PadAxis::LeftTrigger, -0.4),
            None,
            "a trigger has no other side"
        );
    }

    #[test]
    fn letting_go_names_what_was_held_and_only_once() {
        let mut held = Held::default();
        held.axis(PadAxis::RightY, -0.8);
        held.axis(PadAxis::RightTrigger, 1.0);
        held.button(PadButton::South, true);
        held.button(PadButton::DPadRight, true);
        held.button(PadButton::DPadRight, false);
        let mut let_go = Vec::new();
        held.release(|message| let_go.push(message));
        assert_eq!(
            let_go,
            [
                PadMessage::Axis {
                    axis: PadAxis::RightY,
                    value: 0.0
                },
                PadMessage::Axis {
                    axis: PadAxis::RightTrigger,
                    value: 0.0
                },
                PadMessage::Button {
                    button: PadButton::South,
                    down: false
                },
            ],
            "what was held"
        );
        held.release(|message| let_go.push(message));
        assert_eq!(let_go.len(), 3, "nothing the second time");
    }

    #[test]
    fn every_part_has_its_own_name_and_tag() {
        let mut names: Vec<&str> = PadAxis::ALL.iter().map(|a| a.label()).collect();
        names.extend(PadButton::ALL.iter().map(|b| b.label()));
        names.extend(PadAxis::ALL.iter().map(|a| a.tag()));
        names.extend(PadButton::ALL.iter().map(|b| b.tag()));
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count, "{names:?}");
    }
}

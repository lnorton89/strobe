// ============================================================================
// Module:       strobe_app::vr_remote
// Description:  Steering a show from VR controllers (the `vr` feature):
//               picking a setting and changing it with the trackpad and
//               trigger, stepping scenes, recentring, the haptic ticks that
//               say what happened, and the label that names it.
//
// Dependencies: strobe-gfx (gl::xr::Hand, vr::Origin); strobe-scene
//               (ControlBank, ControlKind)
// ============================================================================

//! VR controllers (D579).
//!
//! With a headset on, the control window is out of sight. This turns the
//! two controllers into a remote for the playing scene's settings, so the
//! operator never has to look at them:
//!
//! | Hand | Input | Does |
//! |---|---|---|
//! | right | trackpad click left / right | the previous / next setting |
//! | right | trackpad swipe up / down | changes the setting (a slider's value, an XY pad's position with the swipe's two axes, a colour's hue, a list's choice) |
//! | right | trackpad click up / down | a step: a tenth of the range, or the next choice |
//! | right | trackpad click in the middle | flips a toggle, fires a bang, puts anything else back to its default |
//! | right | trigger | pushes a slider towards its top for as long as it is held, then lets it go back; presses a toggle or a bang |
//! | right | menu | switches between the scene's settings and the output's (master, colour, mirrors) |
//! | left | trackpad click left / right | the previous / next scene |
//! | left | grip | recentre: here and this way become the middle |
//! | left | trigger (held) | shows what is selected, without changing it |
//!
//! Every change gives a vibration: a tick per twentieth of a slider's range,
//! a firmer knock at its ends and its default, a click on a new selection,
//! so the hand knows what happened without the eye. The label (see
//! `strobe_gfx::vr_label`) names the setting and shows its value for a
//! couple of seconds after each touch.
//!
//! Nothing here touches GL or OpenXR: [`Remote::update`] takes the hands
//! and the banks and says what to do, so it is tested with no headset.

use std::time::{Duration, Instant};
use strobe_gfx::gl::xr::Hand;
use strobe_scene::control::def::Values;
use strobe_scene::control::{ControlBank, ControlKind};

/// How long the label stays after the last touch, and how long it fades.
const LABEL_FOR: Duration = Duration::from_millis(2500);
const LABEL_FADE: Duration = Duration::from_millis(400);

/// A full swipe across the trackpad (from -1 to 1) moves a slider this much
/// of its range.
const SWIPE: f32 = 0.5;
/// A click up or down moves a slider this much of its range.
const STEP: f32 = 0.1;
/// A tick of vibration each time a slider crosses one of this many steps.
const TICKS: f32 = 20.0;
/// How far from the trackpad's middle a click counts as an edge.
const EDGE: f32 = 0.45;
/// The trigger counts as held above this, released below the second.
const TRIGGER_ON: f32 = 0.12;
const TRIGGER_OFF: f32 = 0.06;
/// A list's choice moves once per this much swipe.
const CHOICE_SWIPE: f32 = 0.35;

const LEFT: usize = 0;
const RIGHT: usize = 1;

/// Which settings the right hand edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bank {
    /// The playing scene's own controls.
    Scene,
    /// The output's meta controls (master, colour, mirrors...).
    Output,
}

/// A vibration: which hand, how strong, how long.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pulse {
    pub(crate) hand: usize,
    pub(crate) strength: f32,
    pub(crate) seconds: f32,
}

impl Pulse {
    fn tick(hand: usize) -> Self {
        Self {
            hand,
            strength: 0.15,
            seconds: 0.008,
        }
    }
    fn click(hand: usize) -> Self {
        Self {
            hand,
            strength: 0.35,
            seconds: 0.02,
        }
    }
    fn knock(hand: usize) -> Self {
        Self {
            hand,
            strength: 0.7,
            seconds: 0.03,
        }
    }
}

/// What one update asks of the app.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Outcome {
    /// Step the library this many scenes.
    pub(crate) step_scene: Option<isize>,
    /// Recentre the view on the head.
    pub(crate) recentre: bool,
    /// At most one vibration per hand.
    pub(crate) pulses: [Option<Pulse>; 2],
    /// The label's text changed: draw it again.
    pub(crate) label_changed: bool,
}

impl Outcome {
    fn pulse(&mut self, pulse: Pulse) {
        if let Some(slot) = self.pulses.get_mut(pulse.hand) {
            // The stronger of two in one frame.
            if slot.is_none_or(|old| old.strength < pulse.strength) {
                *slot = Some(pulse);
            }
        }
    }
}

/// The label's words.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct LabelText {
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) fill: Option<f32>,
}

/// The trigger's push on a slider: the control, and its value before.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Push {
    bank: Bank,
    index: usize,
    from: f32,
}

/// The controllers' state between frames.
#[derive(Debug)]
pub(crate) struct Remote {
    session: Option<u64>,
    bank: Bank,
    selected: [usize; 2],
    previous: [Hand; 2],
    choice_swipe: f32,
    push: Option<Push>,
    label: LabelText,
    shown_at: Option<Instant>,
}

impl Default for Remote {
    fn default() -> Self {
        Self {
            session: None,
            bank: Bank::Scene,
            selected: [0; 2],
            previous: [Hand::default(); 2],
            choice_swipe: 0.0,
            push: None,
            label: LabelText::default(),
            shown_at: None,
        }
    }
}

/// The part of a control's definition the remote needs, copied out so the
/// bank can be written while it is used (and nothing is allocated a frame).
#[derive(Debug, Clone, Copy)]
struct Spec {
    kind: ControlKind,
    min: Values,
    max: Values,
    default: Values,
    target: Values,
}

impl Spec {
    fn of(bank: &ControlBank, index: usize) -> Option<Self> {
        let def = bank.defs().get(index)?;
        Some(Self {
            kind: def.kind,
            min: def.min,
            max: def.max,
            default: def.default,
            target: bank.target(index).copied()?,
        })
    }

    /// Component `i` of `value`, from 0 at its minimum to 1 at its maximum.
    fn normalize(&self, i: usize, value: f32) -> f32 {
        let (Some(min), Some(max)) = (self.min.get(i), self.max.get(i)) else {
            return 0.0;
        };
        let span = max - min;
        if span.abs() < f32::EPSILON {
            0.0
        } else {
            ((value - min) / span).clamp(0.0, 1.0)
        }
    }

    /// Component `i` of the target, normalised.
    fn at(&self, i: usize) -> f32 {
        self.target
            .get(i)
            .map_or(0.0, |value| self.normalize(i, *value))
    }

    /// Component `i` of the default, normalised.
    fn home(&self, i: usize) -> f32 {
        self.default
            .get(i)
            .map_or(0.0, |value| self.normalize(i, *value))
    }
}

/// A control's name as the label shows it.
fn spoken(name: &str) -> String {
    name.replace('_', " ")
}

/// HSV hue (0 to 1) of an RGB colour, and its saturation and value.
fn hsv([r, g, b]: [f32; 3]) -> [f32; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta <= f32::EPSILON {
        0.0
    } else if max == r {
        ((g - b) / delta).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / delta + 2.0) / 6.0
    } else {
        ((r - g) / delta + 4.0) / 6.0
    };
    let saturation = if max <= f32::EPSILON {
        0.0
    } else {
        delta / max
    };
    [hue, saturation, max]
}

/// RGB of an HSV colour.
fn rgb([hue, saturation, value]: [f32; 3]) -> [f32; 3] {
    let h = hue.rem_euclid(1.0) * 6.0;
    let c = value * saturation;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let m = value - c;
    let [r, g, b] = match h as u32 {
        0 => [c, x, 0.0],
        1 => [x, c, 0.0],
        2 => [0.0, c, x],
        3 => [0.0, x, c],
        4 => [x, 0.0, c],
        _ => [c, 0.0, x],
    };
    [r + m, g + m, b + m]
}

/// Where on the trackpad a click landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Left,
    Right,
    Up,
    Down,
    Middle,
}

fn spot([x, y]: [f32; 2]) -> Spot {
    if x.abs() >= EDGE && x.abs() >= y.abs() {
        if x < 0.0 { Spot::Left } else { Spot::Right }
    } else if y.abs() >= EDGE {
        if y < 0.0 { Spot::Down } else { Spot::Up }
    } else {
        Spot::Middle
    }
}

impl Remote {
    /// The label's words now, and how visible it is (0 to 1), or `None`
    /// once it has faded.
    pub(crate) fn label(&self, now: Instant) -> Option<(&LabelText, f32)> {
        let age = now.duration_since(self.shown_at?);
        if age >= LABEL_FOR {
            return None;
        }
        let left = (LABEL_FOR - age).as_secs_f32();
        let alpha = (left / LABEL_FADE.as_secs_f32()).min(1.0);
        Some((&self.label, alpha))
    }

    /// The bank the right hand edits.
    #[cfg(test)]
    pub(crate) fn bank(&self) -> Bank {
        self.bank
    }

    /// One frame of both controllers against the playing scene's banks:
    /// `scene` and `output` (its meta bank), with `session` its id and
    /// `title` its name.
    pub(crate) fn update(
        &mut self,
        hands: [Hand; 2],
        live: Option<(u64, &str, &mut ControlBank, &mut ControlBank)>,
        now: Instant,
    ) -> Outcome {
        let mut out = Outcome::default();
        let [left, right] = hands;
        let [was_left, was_right] = self.previous;
        self.previous = hands;

        // Left hand: scenes, recentre, a look at the selection.
        if left.pad_click && !was_left.pad_click {
            match spot(left.pad) {
                Spot::Left => out.step_scene = Some(-1),
                Spot::Right => out.step_scene = Some(1),
                Spot::Up | Spot::Down | Spot::Middle => {}
            }
            if out.step_scene.is_some() {
                out.pulse(Pulse::knock(LEFT));
            }
        }
        if left.grip && !was_left.grip {
            out.recentre = true;
            out.pulse(Pulse::knock(LEFT));
        }

        let Some((session, title, scene, output)) = live else {
            return out;
        };
        if self.session != Some(session) {
            // A new scene: back to its first setting, and say its name.
            self.session = Some(session);
            self.selected[0] = 0;
            self.push = None;
            self.choice_swipe = 0.0;
            if left.active || right.active {
                self.say(&mut out, title.to_string(), "SCENE".to_string(), None, now);
            }
        }
        if right.menu && !was_right.menu {
            self.bank = match self.bank {
                Bank::Scene => Bank::Output,
                Bank::Output => Bank::Scene,
            };
            self.push = None;
            out.pulse(Pulse::click(RIGHT));
        }
        let bank = match self.bank {
            Bank::Scene => scene,
            Bank::Output => output,
        };
        let count = bank.defs().len();
        let slot = match self.bank {
            Bank::Scene => 0,
            Bank::Output => 1,
        };
        if count == 0 {
            if right.pad_click && !was_right.pad_click {
                self.say(
                    &mut out,
                    title.to_string(),
                    "NO SETTINGS".to_string(),
                    None,
                    now,
                );
            }
            return out;
        }
        let mut index = self.selected[slot].min(count - 1);
        let mut touched = right.menu && !was_right.menu;

        if right.pad_click && !was_right.pad_click {
            touched = true;
            match spot(right.pad) {
                Spot::Left | Spot::Right => {
                    let forward = spot(right.pad) == Spot::Right;
                    index = if forward {
                        (index + 1) % count
                    } else {
                        (index + count - 1) % count
                    };
                    self.choice_swipe = 0.0;
                    self.push = None;
                    out.pulse(Pulse::click(RIGHT));
                }
                Spot::Up => step(bank, index, 1.0, &mut out),
                Spot::Down => step(bank, index, -1.0, &mut out),
                Spot::Middle => {
                    middle(bank, index);
                    out.pulse(Pulse::knock(RIGHT));
                }
            }
        } else if right.pad_touch && was_right.pad_touch && !right.pad_click {
            let delta = [
                right.pad[0] - was_right.pad[0],
                right.pad[1] - was_right.pad[1],
            ];
            // A jump this big is the thumb landing somewhere new, not a swipe.
            if delta[0].abs() < 0.5 && delta[1].abs() < 0.5 && (delta[0] != 0.0 || delta[1] != 0.0)
            {
                touched |= self.swipe(bank, index, delta, &mut out);
            }
        }

        // The trigger: push a slider up while held; press a toggle or bang.
        let pulled = right.trigger >= TRIGGER_ON && was_right.trigger < TRIGGER_ON;
        let let_go = right.trigger < TRIGGER_OFF;
        if let Some(spec) = Spec::of(bank, index) {
            match spec.kind {
                ControlKind::Slider(_) | ControlKind::Knob(_) => {
                    if pulled && self.push.is_none() {
                        let from = spec.at(0);
                        self.push = Some(Push {
                            bank: self.bank,
                            index,
                            from,
                        });
                    }
                    if let Some(push) = self
                        .push
                        .filter(|p| p.bank == self.bank && p.index == index)
                    {
                        let value = if let_go {
                            self.push = None;
                            push.from
                        } else {
                            push.from + (1.0 - push.from) * right.trigger.clamp(0.0, 1.0)
                        };
                        bank.set_normalized(index, Some(0), &[value]);
                        touched = true;
                    }
                }
                ControlKind::Toggle { .. } | ControlKind::Bang(_) => {
                    if pulled {
                        bank.press(index);
                        out.pulse(Pulse::knock(RIGHT));
                        touched = true;
                    }
                }
                ControlKind::Xy(_) | ControlKind::Color { .. } | ControlKind::Dropdown { .. } => {}
            }
        }
        if left.trigger >= TRIGGER_ON {
            touched = true;
        }
        self.selected[slot] = index;
        if touched {
            let (name, detail, fill) = describe(bank, index, count);
            let prefix = match self.bank {
                Bank::Scene => "",
                Bank::Output => "OUT ",
            };
            self.say(&mut out, format!("{prefix}{name}"), detail, fill, now);
        }
        out
    }

    /// A swipe of `delta` across the trackpad on control `index`. Returns
    /// whether it changed anything.
    fn swipe(
        &mut self,
        bank: &mut ControlBank,
        index: usize,
        [dx, dy]: [f32; 2],
        out: &mut Outcome,
    ) -> bool {
        let Some(spec) = Spec::of(bank, index) else {
            return false;
        };
        let target = spec.target;
        // A swipe from one edge of the trackpad to the other is 2.
        let move_by = |component: usize, by: f32| {
            let from = spec.at(component);
            (from, (from + by * SWIPE / 2.0).clamp(0.0, 1.0))
        };
        match spec.kind {
            ControlKind::Slider(_) | ControlKind::Knob(_) => {
                let (from, to) = move_by(0, dy);
                bank.set_normalized(index, Some(0), &[to]);
                feel(spec.home(0), from, to, out);
                true
            }
            ControlKind::Xy(_) => {
                let (from_x, to_x) = move_by(0, dx);
                let (from_y, to_y) = move_by(1, dy);
                bank.set_normalized(index, None, &[to_x, to_y]);
                feel(f32::NAN, from_x, to_x, out);
                feel(f32::NAN, from_y, to_y, out);
                true
            }
            ControlKind::Color { .. } => {
                let [h, s, v] = hsv([target[0], target[1], target[2]]);
                let (s, v) = if s < 0.05 { (1.0, v.max(0.5)) } else { (s, v) };
                let next = rgb([h + dy * SWIPE, s, v]);
                bank.set(index, None, &next);
                if ((h + dy * SWIPE) * TICKS).floor() != (h * TICKS).floor() {
                    out.pulse(Pulse::tick(RIGHT));
                }
                true
            }
            ControlKind::Dropdown { .. } => {
                self.choice_swipe += dy;
                if self.choice_swipe.abs() >= CHOICE_SWIPE {
                    let direction = self.choice_swipe.signum();
                    self.choice_swipe = 0.0;
                    step(bank, index, direction, out);
                    true
                } else {
                    false
                }
            }
            ControlKind::Toggle { .. } | ControlKind::Bang(_) => false,
        }
    }

    /// Shows `title` over `detail` from now.
    fn say(
        &mut self,
        out: &mut Outcome,
        title: String,
        detail: String,
        fill: Option<f32>,
        now: Instant,
    ) {
        let text = LabelText {
            title,
            detail,
            fill,
        };
        if text != self.label {
            self.label = text;
            out.label_changed = true;
        }
        if self
            .shown_at
            .is_none_or(|at| now.duration_since(at) >= LABEL_FOR)
        {
            // Back from hidden: hang it again where the head now looks.
            out.label_changed = true;
        }
        self.shown_at = Some(now);
    }
}

/// The vibration for a slider moved from `from` to `to` (normalised): a
/// knock at an end or across `default`, else a tick per step crossed.
fn feel(default: f32, from: f32, to: f32, out: &mut Outcome) {
    if from == to {
        return;
    }
    let at_end = (to <= 0.0 || to >= 1.0) && from > 0.0 && from < 1.0;
    let across_default =
        default.is_finite() && (from - default).signum() != (to - default).signum();
    if at_end || across_default {
        out.pulse(Pulse::knock(RIGHT));
    } else if (from * TICKS).floor() != (to * TICKS).floor() {
        out.pulse(Pulse::tick(RIGHT));
    }
}

/// A click up (`direction` 1) or down (-1) on control `index`.
fn step(bank: &mut ControlBank, index: usize, direction: f32, out: &mut Outcome) {
    let Some(spec) = Spec::of(bank, index) else {
        return;
    };
    let target = spec.target;
    match spec.kind {
        ControlKind::Slider(_) | ControlKind::Knob(_) | ControlKind::Xy(_) => {
            // An XY pad steps up and down.
            let component = usize::from(matches!(spec.kind, ControlKind::Xy(_)));
            let from = spec.at(component);
            let to = (from + direction * STEP).clamp(0.0, 1.0);
            bank.set_normalized(index, Some(component), &[to]);
            out.pulse(Pulse::click(RIGHT));
            feel(spec.home(component), from, to, out);
        }
        ControlKind::Dropdown { .. } => {
            let options = spec.max[0].round().max(0.0);
            let next = (target[0].round() + direction).rem_euclid(options + 1.0);
            bank.set(index, Some(0), &[next]);
            out.pulse(Pulse::click(RIGHT));
        }
        ControlKind::Color { .. } => {
            let [h, s, v] = hsv([target[0], target[1], target[2]]);
            bank.set(index, None, &rgb([h + direction / 12.0, s.max(0.05), v]));
            out.pulse(Pulse::click(RIGHT));
        }
        ControlKind::Toggle { .. } => {
            bank.set_normalized(index, Some(0), &[if direction > 0.0 { 1.0 } else { 0.0 }]);
            out.pulse(Pulse::knock(RIGHT));
        }
        ControlKind::Bang(_) => {
            bank.press(index);
            out.pulse(Pulse::knock(RIGHT));
        }
    }
}

/// A click in the trackpad's middle on control `index`: a toggle flips, a
/// bang fires, anything else goes back to its default.
fn middle(bank: &mut ControlBank, index: usize) {
    let Some(kind) = bank.defs().get(index).map(|def| def.kind) else {
        return;
    };
    match kind {
        ControlKind::Toggle { .. } | ControlKind::Bang(_) => bank.press(index),
        ControlKind::Slider(_)
        | ControlKind::Knob(_)
        | ControlKind::Xy(_)
        | ControlKind::Color { .. }
        | ControlKind::Dropdown { .. } => bank.reset(index),
    }
}

/// The label's title, detail and bar for control `index` of `count`.
fn describe(bank: &ControlBank, index: usize, count: usize) -> (String, String, Option<f32>) {
    let Some(def) = bank.defs().get(index) else {
        return (String::new(), String::new(), None);
    };
    let target = bank.target(index).copied().unwrap_or_default();
    let title = format!("{} {}/{count}", spoken(&def.name), index + 1);
    match def.kind {
        ControlKind::Slider(_) | ControlKind::Knob(_) => (
            title,
            format!("{:.2}", target[0]),
            Some(def.normalize(0, target[0])),
        ),
        ControlKind::Xy(_) => (title, format!("{:.2} {:.2}", target[0], target[1]), None),
        ControlKind::Color { .. } => {
            let [h, ..] = hsv([target[0], target[1], target[2]]);
            (title, format!("HUE {:.0}", h * 360.0), Some(h))
        }
        ControlKind::Toggle { .. } => {
            let on = def.normalize(0, target[0]) >= 0.5;
            (title, if on { "ON" } else { "OFF" }.to_string(), None)
        }
        ControlKind::Bang(_) => (title, "PRESS".to_string(), None),
        ControlKind::Dropdown { .. } => {
            let choice = target[0].round().max(0.0) as usize;
            let label = def
                .labels
                .get(choice)
                .cloned()
                .unwrap_or_else(|| format!("{choice}"));
            (title, label, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use strobe_scene::scene::SceneDef;

    fn bank(json: &str) -> Result<ControlBank> {
        let def = SceneDef::parse(json, "test")?;
        Ok(ControlBank::new(def.controls)?)
    }

    fn two() -> Result<(ControlBank, ControlBank)> {
        let scene = bank(
            r#"{ "CONTROLS": [
                { "NAME": "glow", "TYPE": "slider", "MIN": 0.0, "MAX": 2.0, "DEFAULT": 1.0 },
                { "NAME": "on_off", "TYPE": "toggle", "DEFAULT": 0.0 }
            ] }"#,
        )?;
        let output =
            bank(r#"{ "CONTROLS": [ { "NAME": "master", "TYPE": "slider", "DEFAULT": 1.0 } ] }"#)?;
        Ok((scene, output))
    }

    fn hand() -> Hand {
        Hand {
            active: true,
            ..Hand::default()
        }
    }

    fn frame(
        remote: &mut Remote,
        left: Hand,
        right: Hand,
        scene: &mut ControlBank,
        output: &mut ControlBank,
        now: Instant,
    ) -> Outcome {
        remote.update([left, right], Some((7, "Test", scene, output)), now)
    }

    #[test]
    fn a_right_click_on_the_right_edge_selects_the_next_setting() -> Result<()> {
        let (mut scene, mut output) = two()?;
        let mut remote = Remote::default();
        let now = Instant::now();
        frame(&mut remote, hand(), hand(), &mut scene, &mut output, now);
        let click = Hand {
            pad: [0.9, 0.0],
            pad_click: true,
            ..hand()
        };
        let out = frame(&mut remote, hand(), click, &mut scene, &mut output, now);
        assert!(out.pulses[RIGHT].is_some(), "a click is felt");
        let label = remote.label(now).map(|(text, _)| text.title.clone());
        assert_eq!(label.as_deref(), Some("on off 2/2"), "the toggle is named");
        Ok(())
    }

    #[test]
    fn a_swipe_up_raises_a_slider_and_a_middle_click_resets_it() -> Result<()> {
        let (mut scene, mut output) = two()?;
        let mut remote = Remote::default();
        let now = Instant::now();
        let touch = |y: f32| Hand {
            pad: [0.0, y],
            pad_touch: true,
            ..hand()
        };
        frame(
            &mut remote,
            hand(),
            touch(-0.4),
            &mut scene,
            &mut output,
            now,
        );
        frame(
            &mut remote,
            hand(),
            touch(0.0),
            &mut scene,
            &mut output,
            now,
        );
        let raised = scene.target(0).map_or(0.0, |v| v[0]);
        assert!(raised > 1.0, "glow went up from 1.0: {raised}");
        let click = Hand {
            pad: [0.0, 0.0],
            pad_click: true,
            pad_touch: true,
            ..hand()
        };
        frame(&mut remote, hand(), click, &mut scene, &mut output, now);
        let reset = scene.target(0).map_or(0.0, |v| v[0]);
        assert!((reset - 1.0).abs() < 1.0e-6, "back to the default: {reset}");
        Ok(())
    }

    #[test]
    fn the_trigger_pushes_a_slider_up_and_lets_it_back() -> Result<()> {
        let (mut scene, mut output) = two()?;
        let mut remote = Remote::default();
        let now = Instant::now();
        frame(&mut remote, hand(), hand(), &mut scene, &mut output, now);
        let pull = |t: f32| Hand {
            trigger: t,
            ..hand()
        };
        frame(&mut remote, hand(), pull(1.0), &mut scene, &mut output, now);
        let pushed = scene.target(0).map_or(0.0, |v| v[0]);
        assert!((pushed - 2.0).abs() < 1.0e-5, "all the way up: {pushed}");
        frame(&mut remote, hand(), pull(0.0), &mut scene, &mut output, now);
        let back = scene.target(0).map_or(0.0, |v| v[0]);
        assert!((back - 1.0).abs() < 1.0e-5, "and back: {back}");
        Ok(())
    }

    #[test]
    fn the_menu_switches_to_the_outputs_settings() -> Result<()> {
        let (mut scene, mut output) = two()?;
        let mut remote = Remote::default();
        let now = Instant::now();
        frame(&mut remote, hand(), hand(), &mut scene, &mut output, now);
        let menu = Hand {
            menu: true,
            ..hand()
        };
        frame(&mut remote, hand(), menu, &mut scene, &mut output, now);
        assert_eq!(remote.bank(), Bank::Output, "the output's settings");
        let title = remote.label(now).map(|(text, _)| text.title.clone());
        assert_eq!(
            title.as_deref(),
            Some("OUT master 1/1"),
            "named as the output's"
        );
        Ok(())
    }

    #[test]
    fn the_left_hand_steps_scenes_and_recentres() -> Result<()> {
        let (mut scene, mut output) = two()?;
        let mut remote = Remote::default();
        let now = Instant::now();
        frame(&mut remote, hand(), hand(), &mut scene, &mut output, now);
        let back = Hand {
            pad: [-0.9, 0.1],
            pad_click: true,
            ..hand()
        };
        let out = frame(&mut remote, back, hand(), &mut scene, &mut output, now);
        assert_eq!(out.step_scene, Some(-1), "the previous scene");
        let grip = Hand {
            grip: true,
            ..hand()
        };
        let out = frame(&mut remote, grip, hand(), &mut scene, &mut output, now);
        assert!(out.recentre, "recentre");
        Ok(())
    }

    #[test]
    fn the_label_fades_and_goes() -> Result<()> {
        let (mut scene, mut output) = two()?;
        let mut remote = Remote::default();
        let now = Instant::now();
        let peek = Hand {
            trigger: 1.0,
            ..hand()
        };
        frame(&mut remote, peek, hand(), &mut scene, &mut output, now);
        assert!(
            remote.label(now).is_some_and(|(_, alpha)| alpha == 1.0),
            "shown at once"
        );
        let fading = now + LABEL_FOR - LABEL_FADE / 2;
        assert!(
            remote
                .label(fading)
                .is_some_and(|(_, alpha)| alpha > 0.4 && alpha < 0.6),
            "half faded"
        );
        assert!(remote.label(now + LABEL_FOR).is_none(), "gone");
        Ok(())
    }

    #[test]
    fn hue_round_trips_through_hsv() {
        for colour in [[1.0, 0.0, 0.0], [0.2, 0.6, 0.9], [0.5, 0.5, 0.1]] {
            let back = rgb(hsv(colour));
            assert!(
                colour.iter().zip(back).all(|(a, b)| (a - b).abs() < 1.0e-5),
                "{colour:?} -> {back:?}"
            );
        }
    }
}

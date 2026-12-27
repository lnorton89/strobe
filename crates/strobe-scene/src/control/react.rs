// ============================================================================
// Module:       strobe_scene::control::react
// Description:  Reactions: a band of the sound, an event in the music or an
//               LFO moving a control around the value a person set.
//
// Dependencies: serde; crate::control::{def, kind}
// ============================================================================

//! Reactions: what moves a control by itself (D1219 to D1224).
//!
//! A [`Reaction`] belongs to one control of a [`super::ControlBank`]. It
//! takes a number from its [`Source`] each tick, shapes it with an attack
//! and a release, and pushes the control's **output** by `amount` of its
//! range. The control's target is never written: it stays the operator's, so
//! presets, MIDI pickup, undo and remotes see the value a person chose, and
//! taking the reaction off gives exactly that value back (D1219).
//!
//! What each kind of control does with the push (D1221):
//!
//! | Kind | The push |
//! |---|---|
//! | slider, knob, xy | added to the output, after the control's own smoothing |
//! | `speed`, `traveler` | added to the rate; the distance travelled stays |
//! | toggle | flips it past half; a `smooth` one is moved like a slider |
//! | dropdown | steps through the options |
//! | color | toward the lightest colour, or the darkest below zero |
//! | bang | pressed by it; it has no value to push |
//!
//! **Time.** Everything steps by `dt`: the follower and the envelope are
//! solved exactly over a frame, so two frame rates draw one curve, and an
//! LFO in time with the music follows the beat grid, easing over when the
//! estimate of where bars start changes. Nothing
//! here reads a clock (D1220).
//!
//! **Flashing.** An LFO turns over at most [`FASTEST`] times a second, and
//! what can only jump (a toggle, a dropdown, a bang) is not jumped by a
//! reaction more often than that (D1223).

use crate::control::def::{ControlDef, Values};
use crate::control::kind::{ControlKind, Mode};
use serde::{Deserialize, Serialize};

/// The most cycles a second an LFO turns over, and the most jumps a second
/// a reaction gives a control that can only jump: three flashes a second is
/// the general flash threshold (WCAG 2.3.1), which the forge's gate holds
/// scenes to as well.
pub const FASTEST: f32 = 3.0;

/// The longest attack, in seconds.
pub const MAX_ATTACK: f32 = 2.0;

/// The longest release, in seconds.
pub const MAX_RELEASE: f32 = 8.0;

/// The longest LFO in time with the music, in beats.
pub const MAX_BEATS: f32 = 128.0;

/// The slowest free LFO, in cycles a second.
pub const SLOWEST: f32 = 0.01;

/// The least time between two jumps, in seconds: a hair under the third of
/// a second, so beats exactly that far apart are not lost to rounding.
const REST: f32 = 1.0 / FASTEST - 0.01;

/// Beats in a bar, as the playlist counts them.
const BAR: f64 = 4.0;

/// How many time constants an attack or release time spans: after it, 95 %
/// of the way is covered.
const SETTLED: f32 = 3.0;

/// How far the push must pass the middle to flip a switch, and how far back
/// to flip it again, so a level hovering there does not chatter.
const HYSTERESIS: f32 = 0.05;

/// How far a band falls under a bang's threshold before it can press again,
/// as a share of the threshold.
const REARM: f32 = 0.7;

/// How strong a hit must be to move a reaction one step along, `0..1`: what
/// a new reaction asks of a hit before it presses a button.
const STEP_HIT: f32 = 0.5;

/// The most steps in one turn of a reaction that steps along.
pub const MAX_STEPS: u16 = 256;

/// A part of the sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Band {
    /// The whole sound (`syn_Level`, `syn_Hits`).
    All,
    /// The bass (`syn_BassLevel`, `syn_BassHits`).
    Bass,
    /// The mids (`syn_MidLevel`, `syn_MidHits`).
    Mid,
    /// The upper mids (`syn_MidHighLevel`, `syn_MidHighHits`).
    MidHigh,
    /// The highs (`syn_HighLevel`, `syn_HighHits`).
    High,
    /// The operator's frequency window, beside the others: no uniform holds
    /// it, and where it lies is the host's setting, not the reaction's
    /// (D1330).
    Window,
}

impl Band {
    /// How many there are.
    pub const COUNT: usize = 6;

    /// Every band, low to high, the whole sound first and the operator's
    /// own last.
    pub const ALL: [Self; Self::COUNT] = [
        Self::All,
        Self::Bass,
        Self::Mid,
        Self::MidHigh,
        Self::High,
        Self::Window,
    ];

    /// The band's place in [`Signals::levels`] and [`Signals::hits`].
    pub const fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Bass => 1,
            Self::Mid => 2,
            Self::MidHigh => 3,
            Self::High => 4,
            Self::Window => 5,
        }
    }
}

/// What of a band is followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Follow {
    /// Its hits: up on each one, down between them.
    #[default]
    Hits,
    /// How loud it is.
    Level,
}

/// Something that happens in the music.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    /// Every beat of the grid.
    Beat,
    /// The first beat of every bar, as the playlist counts bars.
    Downbeat,
    /// The energy came back after a breakdown.
    Drop,
    /// The bass fell away and stayed away.
    Breakdown,
    /// Another song started.
    Song,
}

impl Event {
    /// Every event, the most frequent first.
    pub const ALL: [Self; 5] = [
        Self::Beat,
        Self::Downbeat,
        Self::Drop,
        Self::Breakdown,
        Self::Song,
    ];
}

/// The shape of an LFO.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// Smoothly up and down, starting low.
    #[default]
    Sine,
    /// Straight up and straight down, starting low.
    Triangle,
    /// Straight up, then back at once.
    RampUp,
    /// A ramp up that starts slowly and ends fast.
    Exponential,
    /// A ramp up that starts fast and ends slowly.
    Logarithmic,
    /// Up at once, then straight down.
    RampDown,
    /// Up for the first half, down for the second.
    Square,
    /// A new random level each cycle, held.
    Steps,
    /// From one random level to the next, smoothly.
    Drift,
}

impl Shape {
    /// Every shape.
    pub const ALL: [Self; 9] = [
        Self::Sine,
        Self::Triangle,
        Self::RampUp,
        Self::Exponential,
        Self::Logarithmic,
        Self::RampDown,
        Self::Square,
        Self::Steps,
        Self::Drift,
    ];

    /// The shape's height, `0..1`, `cycles` turns from its start. `seed`
    /// keeps two random ones apart.
    pub fn at(self, cycles: f64, seed: u32) -> f32 {
        if !cycles.is_finite() {
            return 0.0;
        }
        let whole = cycles.floor();
        let p = (cycles - whole) as f32;
        let cycle = whole as i64;
        match self {
            Self::Sine => 0.5 - 0.5 * (std::f32::consts::TAU * p).cos(),
            Self::Triangle => 1.0 - (2.0 * p - 1.0).abs(),
            Self::RampUp => p,
            Self::Exponential => bent(p),
            Self::Logarithmic => 1.0 - bent(1.0 - p),
            Self::RampDown => 1.0 - p,
            Self::Square => {
                if p < 0.5 {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Steps => noise(cycle, seed),
            Self::Drift => {
                let (from, to) = (noise(cycle, seed), noise(cycle.wrapping_add(1), seed));
                from + (to - from) * p * p * (3.0 - 2.0 * p)
            }
        }
    }
}

/// How far a curved ramp bends: it is a fifth as steep as a straight one at
/// one end, and four times as steep at the other.
const BEND: f32 = 3.0;

/// `p` on an exponential curve from 0 to 1.
fn bent(p: f32) -> f32 {
    (BEND * p).exp_m1() / BEND.exp_m1()
}

/// A level in `0..1` for `cycle`: the same one every time it is asked for,
/// so a show drawn twice is drawn the same (`SplitMix64`'s finaliser).
fn noise(cycle: i64, seed: u32) -> f32 {
    let mut x = cycle
        .cast_unsigned()
        .wrapping_add(u64::from(seed) << 32)
        .wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    (x >> 40) as f32 / 16_777_215.0
}

/// How fast an LFO turns over.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rate {
    /// Once in this many beats, in step with the grid.
    Beats(f32),
    /// This many times a second, whatever the music does.
    Hz(f32),
}

/// What moves a control.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Source {
    /// A part of the sound.
    Band {
        /// Which part.
        band: Band,
        /// Its hits or how loud it is.
        follow: Follow,
    },
    /// Something that happens in the music.
    Event {
        /// What.
        event: Event,
    },
    /// A steady movement of its own.
    Lfo {
        /// Its shape.
        shape: Shape,
        /// How fast it turns over.
        rate: Rate,
        /// Whether it swings to both sides of the control's own value
        /// instead of away from it and back.
        both: bool,
    },
}

/// Which directions of an xy pad react.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axes {
    /// Both.
    #[default]
    Both,
    /// Left and right only.
    X,
    /// Up and down only.
    Y,
}

impl Axes {
    fn is_both(&self) -> bool {
        matches!(self, Self::Both)
    }

    /// Whether component `i` is moved.
    const fn moves(self, i: usize) -> bool {
        match self {
            Self::Both => true,
            Self::X => i == 0,
            Self::Y => i == 1,
        }
    }
}

/// A reaction that steps along: each hit or event moves it one step round
/// `shape`, and it stays there until the next (D1358).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Steps {
    /// What it goes along. A ramp, straight or curved, carries on from the
    /// other end of the control's range; the others turn round and come back.
    pub shape: Shape,
    /// How many steps make one turn, `1..=`[`MAX_STEPS`].
    pub count: u16,
}

impl Steps {
    /// Whether it goes past the end of the range and on from the other.
    pub const fn wraps(self) -> bool {
        matches!(
            self.shape,
            Shape::RampUp | Shape::RampDown | Shape::Exponential | Shape::Logarithmic
        )
    }
}

/// What moves one control, and how far.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Written", into = "Written")]
pub struct Reaction {
    /// What moves it.
    pub source: Source,
    /// Seconds to rise, `0..=`[`MAX_ATTACK`].
    pub attack: f32,
    /// Seconds to fall back, `0..=`[`MAX_RELEASE`].
    pub release: f32,
    /// How far it goes at most, as a share of the control's range,
    /// `-1..=1`; below zero it goes down. For a bang a band presses, how
    /// little sound is enough.
    pub amount: f32,
    /// Which directions of an xy pad react; nothing on any other control.
    pub axes: Axes,
    /// Set for a reaction that steps along instead of rising and falling
    /// back: only on hits and events ([`Source::can_step`]). `attack` is
    /// then how long a step takes, and `release` is not used.
    pub step: Option<Steps>,
}

/// Which [`Source`] a [`Written`] reaction has.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum On {
    Band,
    Event,
    Lfo,
}

/// A [`Reaction`] as files hold it: one flat table, whatever its source.
///
/// Written out by hand because serde's own `flatten` and `tag` generate far
/// more code for the same text, and every visitor to the website's sandbox
/// downloads this (D1222).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Written {
    on: On,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    band: Option<Band>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    follow: Option<Follow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    event: Option<Event>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shape: Option<Shape>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rate: Option<Rate>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    both: bool,
    #[serde(default)]
    attack: f32,
    #[serde(default)]
    release: f32,
    amount: f32,
    #[serde(default, skip_serializing_if = "Axes::is_both")]
    axes: Axes,
    /// The shape stepped along, for a reaction that does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    step: Option<Shape>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    steps: Option<u16>,
}

impl From<Reaction> for Written {
    fn from(reaction: Reaction) -> Self {
        let mut written = Self {
            on: On::Band,
            band: None,
            follow: None,
            event: None,
            shape: None,
            rate: None,
            both: false,
            attack: reaction.attack,
            release: reaction.release,
            amount: reaction.amount,
            axes: reaction.axes,
            step: reaction.step.map(|step| step.shape),
            steps: reaction.step.map(|step| step.count),
        };
        match reaction.source {
            Source::Band { band, follow } => {
                written.band = Some(band);
                written.follow = Some(follow);
            }
            Source::Event { event } => {
                written.on = On::Event;
                written.event = Some(event);
            }
            Source::Lfo { shape, rate, both } => {
                written.on = On::Lfo;
                written.shape = Some(shape);
                written.rate = Some(rate);
                written.both = both;
            }
        }
        written
    }
}

impl TryFrom<Written> for Reaction {
    type Error = &'static str;

    fn try_from(written: Written) -> Result<Self, Self::Error> {
        let source = match written.on {
            On::Band => Source::Band {
                band: written.band.ok_or("a reaction on a band names no band")?,
                follow: written.follow.unwrap_or_default(),
            },
            On::Event => Source::Event {
                event: written.event.ok_or("a reaction on an event names none")?,
            },
            On::Lfo => Source::Lfo {
                shape: written.shape.unwrap_or_default(),
                rate: written.rate.ok_or("a reaction on an LFO has no rate")?,
                both: written.both,
            },
        };
        Ok(Self {
            source,
            attack: written.attack,
            release: written.release,
            amount: written.amount,
            axes: written.axes,
            step: written.step.map(|shape| Steps {
                shape,
                count: written.steps.unwrap_or(16),
            }),
        })
    }
}

impl Source {
    /// Whether a reaction to this can step along: it happens at a moment,
    /// where a level and an LFO only ever move.
    pub const fn can_step(self) -> bool {
        matches!(
            self,
            Self::Event { .. }
                | Self::Band {
                    follow: Follow::Hits,
                    ..
                }
        )
    }

    /// The attack and release this source starts with, in seconds: quick
    /// up and a visible fall, except for an LFO, whose shape is its own.
    pub const fn times(self) -> (f32, f32) {
        match self {
            Self::Band {
                follow: Follow::Hits,
                ..
            } => (0.01, 0.25),
            Self::Band {
                follow: Follow::Level,
                ..
            } => (0.05, 0.4),
            Self::Event {
                event: Event::Beat | Event::Downbeat,
            } => (0.02, 0.4),
            Self::Event {
                event: Event::Drop | Event::Breakdown | Event::Song,
            } => (0.05, 4.0),
            Self::Lfo { .. } => (0.0, 0.0),
        }
    }
}

impl Reaction {
    /// The reaction a control starts with for `source`: one that is seen to
    /// move at once. Half the range, away from the nearer end; a switch the
    /// whole way.
    pub fn new(source: Source, def: &ControlDef, target: &Values) -> Self {
        let (attack, release) = source.times();
        let dims = def.dims().max(1);
        let position = match def.kind {
            ControlKind::Dropdown { .. } => {
                if def.max[0] > 0.0 {
                    target[0] / def.max[0]
                } else {
                    0.0
                }
            }
            ControlKind::Slider(_)
            | ControlKind::Knob(_)
            | ControlKind::Xy(_)
            | ControlKind::Color { .. }
            | ControlKind::Toggle { .. }
            | ControlKind::Bang(_) => {
                (0..dims).map(|i| def.normalize(i, target[i])).sum::<f32>() / dims as f32
            }
        };
        let size = match def.kind {
            ControlKind::Toggle { .. } | ControlKind::Dropdown { .. } => 1.0,
            ControlKind::Slider(_)
            | ControlKind::Knob(_)
            | ControlKind::Xy(_)
            | ControlKind::Color { .. }
            | ControlKind::Bang(_) => 0.5,
        };
        let down = position > 0.5 && !matches!(def.kind, ControlKind::Bang(_));
        Self {
            source,
            attack,
            release,
            amount: if down { -size } else { size },
            axes: Axes::Both,
            step: None,
        }
    }

    /// The reaction with every number finite and in its range, for one that
    /// came from a file.
    #[must_use]
    pub fn checked(mut self) -> Self {
        let within = |value: f32, low: f32, high: f32, odd: f32| {
            if value.is_finite() {
                value.clamp(low, high)
            } else {
                odd
            }
        };
        let (attack, release) = self.source.times();
        self.attack = within(self.attack, 0.0, MAX_ATTACK, attack);
        self.release = within(self.release, 0.0, MAX_RELEASE, release);
        self.amount = within(self.amount, -1.0, 1.0, 0.0);
        if let Source::Lfo { rate, .. } = &mut self.source {
            *rate = match *rate {
                Rate::Beats(beats) => Rate::Beats(within(beats, 0.25, MAX_BEATS, 4.0)),
                Rate::Hz(hz) => Rate::Hz(within(hz, SLOWEST, FASTEST, 0.5)),
            };
        }
        if !self.source.can_step() {
            self.step = None;
        }
        if let Some(step) = &mut self.step {
            step.count = step.count.clamp(1, MAX_STEPS);
            // The place is kept within one turn, so what is stepped along
            // must be the same in every turn.
            if matches!(step.shape, Shape::Steps | Shape::Drift) {
                step.shape = Shape::Triangle;
            }
        }
        self
    }
}

/// The beats one turn of an LFO set to `beats` takes at `bpm`: doubled until
/// it turns over no more than [`FASTEST`] times a second.
pub fn period(beats: f32, bpm: f32) -> f32 {
    let mut beats = if beats.is_finite() {
        beats.clamp(0.25, MAX_BEATS)
    } else {
        4.0
    };
    if bpm.is_finite() {
        while bpm / 60.0 / beats > FASTEST && beats < MAX_BEATS {
            beats *= 2.0;
        }
    }
    beats
}

/// What one frame of the music says to every reaction. The host builds one
/// a frame and hands the same one to each bank.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Signals {
    /// How loud each [`Band`] is, `0..1`.
    pub levels: [f32; Band::COUNT],
    /// Each band's hits, `0..1`.
    pub hits: [f32; Band::COUNT],
    /// The tempo, in beats a minute.
    pub bpm: f32,
    /// The beat grid's position; its whole part steps once a beat.
    pub beats: f64,
    /// Which grid beat a bar starts on, `0..4`; 0 while nothing is sure
    /// (D233), as the playlist counts.
    pub downbeat: f64,
    /// How many drops the run has heard.
    pub drops: u64,
    /// How many breakdowns.
    pub breakdowns: u64,
    /// How many times another song started.
    pub songs: u64,
}

impl Signals {
    /// No sound, no beat and nothing happening.
    pub const SILENT: Self = Self {
        levels: [0.0; Band::COUNT],
        hits: [0.0; Band::COUNT],
        bpm: 120.0,
        beats: 0.0,
        downbeat: 0.0,
        drops: 0,
        breakdowns: 0,
        songs: 0,
    };

    /// How many of `event` there have been, and how many seconds ago the
    /// last was, where that is known.
    fn count(&self, event: Event) -> (i64, f32) {
        let steps = |position: f64, beats: f64| {
            if !position.is_finite() {
                return (0, 0.0);
            }
            let whole = position.floor();
            let since = if self.bpm.is_finite() && self.bpm > 1.0 {
                ((position - whole) * beats) as f32 * 60.0 / self.bpm
            } else {
                0.0
            };
            (whole as i64, since)
        };
        let heard = |count: u64| (i64::try_from(count).unwrap_or(i64::MAX), 0.0);
        match event {
            Event::Beat => steps(self.beats, 1.0),
            Event::Downbeat => steps((self.beats - self.downbeat) / BAR, BAR),
            Event::Drop => heard(self.drops),
            Event::Breakdown => heard(self.breakdowns),
            Event::Song => heard(self.songs),
        }
    }
}

/// One control's reaction while it runs.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Slot {
    /// What it is set to.
    pub(super) reaction: Reaction,
    /// The shaped source, `0..1`, or `-1..1` for an LFO that swings both
    /// ways: what `amount` multiplies.
    value: f32,
    /// Whether an event's envelope is still on its way up.
    rising: bool,
    /// A free LFO's turns so far.
    turns: f64,
    /// Where a reaction that steps along, or an LFO, is in its turn, `0..1`.
    at: f64,
    /// Where it is going: ahead of `at` while a step is under way.
    to: f64,
    /// The grid beat a synced LFO counts its bars from, on its way to
    /// [`Signals::downbeat`] ([`Self::bar_from`]); `None` until the first
    /// tick.
    bar: Option<f64>,
    /// The last event or LFO cycle counted; `None` until the first tick, so
    /// what happened before the reaction was made is not answered.
    seen: Option<i64>,
    /// Whether a band may press a bang again.
    armed: bool,
    /// Asked to happen once now, whatever the music does.
    tried: bool,
    /// The option or switch position a jumping control is at.
    place: Option<f32>,
    /// The operator's value when `place` was last worked out.
    base: f32,
    /// Seconds since the control last jumped.
    rested: f32,
    /// What the shader sees.
    pub(super) output: Values,
    /// The same in the units a person sets the control in: a speed
    /// control's rate, a dropdown's option.
    pub(super) shown: Values,
}

/// What a slot asks of its control for one tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Push {
    /// The share of its range the control is pushed by.
    by: f32,
    /// Whether the source fired this tick: a bang's press.
    fired: bool,
}

impl Slot {
    /// A slot for `reaction` on a control now drawn at `output`.
    pub(super) fn new(reaction: Reaction, output: Values, target: Values) -> Self {
        Self {
            reaction: reaction.checked(),
            value: 0.0,
            rising: false,
            turns: 0.0,
            at: 0.0,
            to: 0.0,
            bar: None,
            seen: None,
            armed: true,
            tried: false,
            place: None,
            base: target[0],
            rested: f32::INFINITY,
            output,
            shown: target,
        }
    }

    /// Changes what the reaction is set to. What it was doing goes on when
    /// only a number changed, so dragging one does not restart it.
    pub(super) fn retune(&mut self, reaction: Reaction) {
        let reaction = reaction.checked();
        let same = match (self.reaction.source, reaction.source) {
            (Source::Band { .. }, Source::Band { .. })
            | (Source::Lfo { .. }, Source::Lfo { .. }) => true,
            (Source::Event { event: old }, Source::Event { event: new }) => old == new,
            (Source::Band { .. } | Source::Event { .. } | Source::Lfo { .. }, _) => false,
        };
        // Beginning or ceasing to step starts afresh. One that goes on
        // stepping keeps its place, whatever sets it off now.
        let steps = self.reaction.step.is_some();
        let same_way = steps == reaction.step.is_some();
        self.reaction = reaction;
        if !same_way {
            self.at = 0.0;
            self.to = 0.0;
        }
        if !same_way || !same && !steps {
            self.value = 0.0;
            self.rising = false;
            self.turns = 0.0;
            self.bar = None;
        }
        if !same || matches!(reaction.source, Source::Lfo { .. }) {
            self.seen = None;
        }
    }

    /// Plays an event's reaction once on the next tick.
    pub(super) fn try_now(&mut self) {
        self.tried = true;
    }

    /// The shaped source as it is now.
    pub(super) fn value(&self) -> f32 {
        self.value
    }

    /// Where in its turn it is, `0..1`, for one that has turns.
    pub(super) fn place(&self) -> f32 {
        self.at as f32
    }

    /// Moves the source on by `dt` and says what it asks of the control.
    /// `seed` keeps one control's random LFO from being another's.
    pub(super) fn step(&mut self, dt: f32, signals: &Signals, seed: u32) -> Push {
        let (attack, release) = (self.reaction.attack, self.reaction.release);
        let mut fired = std::mem::take(&mut self.tried);
        match self.reaction.source {
            Source::Band { band, follow } => {
                let of = match follow {
                    Follow::Hits => &signals.hits,
                    Follow::Level => &signals.levels,
                };
                let raw = of.get(band.index()).copied().unwrap_or(0.0);
                let raw = if raw.is_finite() {
                    raw.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let enough = match self.reaction.step {
                    Some(_) => STEP_HIT,
                    None => (1.0 - self.reaction.amount.abs()).clamp(0.05, 1.0),
                };
                if raw >= enough && self.armed {
                    self.armed = false;
                    fired = true;
                } else if raw < enough * REARM {
                    self.armed = true;
                }
                match self.reaction.step {
                    Some(steps) => self.walk(steps, i64::from(fired), dt, dt),
                    None => self.value = follow_to(self.value, raw, attack, release, dt),
                }
            }
            Source::Event { event } => {
                let (count, since) = signals.count(event);
                let mut lead = dt;
                let mut times = i64::from(fired);
                if let Some(seen) = self.seen.filter(|seen| count > *seen) {
                    fired = true;
                    times += count.saturating_sub(seen);
                    lead = since.min(dt);
                }
                // A grid that steps back a little must not count the same
                // beat twice; one that starts over is followed.
                self.seen = Some(match self.seen {
                    Some(seen) if count < seen && seen - count <= 2 => seen,
                    Some(_) | None => count,
                });
                match self.reaction.step {
                    Some(steps) => self.walk(steps, times, lead, dt),
                    None => self.envelope(fired, lead, dt),
                }
            }
            Source::Lfo { shape, rate, both } => {
                let turns = match rate {
                    Rate::Beats(beats) => {
                        let beats = f64::from(period(beats, signals.bpm));
                        (signals.beats - self.bar_from(signals, beats, shape, dt)) / beats
                    }
                    Rate::Hz(hz) => {
                        self.turns += f64::from(hz) * f64::from(dt);
                        self.turns
                    }
                };
                self.at = if turns.is_finite() {
                    turns.rem_euclid(1.0)
                } else {
                    0.0
                };
                let height = shape.at(turns, seed);
                let height = if both { 2.0 * height - 1.0 } else { height };
                self.value = follow_to(self.value, height, attack, release, dt);
                let cycle = if turns.is_finite() {
                    turns.floor() as i64
                } else {
                    0
                };
                fired |= self.seen.is_some_and(|seen| cycle != seen);
                self.seen = Some(cycle);
            }
        }
        self.rested += dt;
        Push {
            by: self.reaction.amount * self.value,
            fired,
        }
    }

    /// Moves a reaction that steps along on by `dt`, with `times` steps taken
    /// `lead` seconds before the end of it. A step takes the attack.
    fn walk(&mut self, steps: Steps, times: i64, lead: f32, dt: f32) {
        self.glide(dt - lead);
        if times > 0 {
            // To a whole step: sixths added up end just short of the turn,
            // where a ramp is at its top and not back at its start.
            let count = f64::from(steps.count.max(1));
            self.to = ((self.to * count).round() + times as f64) / count;
        }
        self.glide(lead);
        // Both together, so a step under way over the end is not undone.
        let whole = self.at.floor();
        self.at -= whole;
        self.to -= whole;
        self.value = steps.shape.at(self.at, 0);
    }

    /// Brings the place in the turn nearer to where it is going.
    fn glide(&mut self, dt: f32) {
        let attack = self.reaction.attack;
        let left = self.to - self.at;
        let left = if attack > 0.0 {
            left * f64::from(-SETTLED * dt / attack).exp()
        } else {
            0.0
        };
        self.at = if left.abs() < 1.0e-4 {
            self.to
        } else {
            self.to - left
        };
    }

    /// The grid beat a synced LFO of `period` beats counts from. The
    /// analyser finds or changes its mind about where bars start while the
    /// music plays; going there at once would throw the control across its
    /// range, so the LFO runs up to half as fast again, or half as slow,
    /// until it is there. It never turns over faster than [`FASTEST`] for
    /// it (D1220).
    fn bar_from(&mut self, signals: &Signals, period: f64, shape: Shape, dt: f32) -> f64 {
        let to = signals.downbeat;
        let Some(from) = self.bar else {
            self.bar = Some(to);
            return to;
        };
        let away = to - from;
        if away == 0.0 {
            return to;
        }
        // Whole turns away is the same height already, except in a drift,
        // where each turn has levels of its own.
        if (away / period).fract() == 0.0 && !matches!(shape, Shape::Drift) {
            self.bar = Some(to);
            self.seen = None;
            return to;
        }
        let a_second = if signals.bpm.is_finite() {
            f64::from(signals.bpm.max(0.0)) / 60.0
        } else {
            0.0
        };
        let most = 0.5 * a_second;
        let faster = (f64::from(FASTEST) * period - a_second).clamp(0.0, most);
        let dt = f64::from(dt);
        let from = from + away.clamp(-faster * dt, most * dt);
        self.bar = Some(from);
        from
    }

    /// Steps an event's envelope: straight up over the attack, then down
    /// over the release. A trigger `lead` seconds before the end of the
    /// step climbs from where the last one had got to by then. The frame
    /// that takes a trigger never shows less than the top it reached: a
    /// fall inside that frame would hide a quick one entirely.
    fn envelope(&mut self, fired: bool, lead: f32, dt: f32) {
        if !fired {
            self.rise_and_fall(dt);
            return;
        }
        self.rise_and_fall(dt - lead);
        self.rising = true;
        if lead < (1.0 - self.value) * self.reaction.attack {
            self.rise_and_fall(lead);
        } else {
            self.value = 1.0;
            self.rising = false;
        }
    }

    /// The envelope's curve for `dt` seconds with nothing new happening.
    fn rise_and_fall(&mut self, dt: f32) {
        let attack = self.reaction.attack;
        let mut left = dt;
        if self.rising {
            let needed = (1.0 - self.value) * attack;
            if left < needed {
                self.value += left / attack;
                return;
            }
            self.value = 1.0;
            self.rising = false;
            left -= needed;
        }
        self.value = follow_to(self.value, 0.0, 0.0, self.reaction.release, left);
    }

    /// A push of `by` on component `i`, from `from`, in raw units.
    fn pushed(&self, def: &ControlDef, i: usize, from: f32, by: f32) -> f32 {
        if by == 0.0 || !self.reaction.axes.moves(i) && matches!(def.kind, ControlKind::Xy(_)) {
            return from;
        }
        let span = match def.kind {
            // Lighter or darker, however light the colour already is, so
            // its hue is kept.
            ControlKind::Color { .. } => {
                if by > 0.0 {
                    def.max[i] - from
                } else {
                    from - def.min[i]
                }
            }
            ControlKind::Slider(_)
            | ControlKind::Knob(_)
            | ControlKind::Xy(_)
            | ControlKind::Toggle { .. }
            | ControlKind::Bang(_)
            | ControlKind::Dropdown { .. } => def.max[i] - def.min[i],
        };
        let at = from + by * span;
        if self.wraps(def.kind) && span.abs() > f32::EPSILON {
            return def.min[i] + ((at - def.min[i]) / span).rem_euclid(1.0) * span;
        }
        def.clamp(i, at)
    }

    /// Whether what is pushed past the end of `kind`'s range goes on from
    /// the other end: a colour has no other end to go on from.
    fn wraps(&self, kind: ControlKind) -> bool {
        self.reaction.step.is_some_and(Steps::wraps)
            && matches!(
                kind,
                ControlKind::Slider(_)
                    | ControlKind::Knob(_)
                    | ControlKind::Xy(_)
                    | ControlKind::Dropdown { .. }
            )
    }

    /// The rate of a `speed` or `traveler` control set to `rate`, pushed.
    pub(super) fn rate(&mut self, def: &ControlDef, rate: &Values, push: Push) -> Values {
        let mut out = *rate;
        for (i, slot) in out.iter_mut().enumerate().take(def.dims()) {
            *slot = self.pushed(def, i, *slot, push.by);
        }
        self.shown = out;
        out
    }

    /// The option of a dropdown set to `target`, pushed.
    pub(super) fn option(&mut self, def: &ControlDef, target: f32, push: Push) -> f32 {
        let last = def.max[0].max(0.0);
        let wraps = self.wraps(def.kind);
        let at = if wraps {
            (target + push.by * (last + 1.0)).rem_euclid(last + 1.0)
        } else {
            target + push.by * last
        };
        // An option is left once the push is a little past the middle to
        // the next, so a level between two does not chatter.
        let near = self
            .place
            .is_some_and(|place| (at - place).abs() < 0.5 + HYSTERESIS);
        let wanted = match self.place {
            Some(place) if near => place,
            // Past the middle between the last and the first is the first.
            Some(_) | None if wraps && at.round() > last => 0.0,
            Some(_) | None => at.round().clamp(0.0, last),
        };
        let place = self.jump(target, wanted, false);
        self.shown = [place, 0.0, 0.0];
        place
    }

    /// Whether a toggle set to `target` is on, pushed, as its raw value.
    fn switch(&mut self, def: &ControlDef, target: f32, push: Push) -> f32 {
        let at = def.normalize(0, target) + push.by;
        let was = self.place.unwrap_or_else(|| def.normalize(0, target));
        let line = if was >= 0.5 {
            0.5 - HYSTERESIS
        } else {
            0.5 + HYSTERESIS
        };
        let wanted = if at >= line { 1.0 } else { 0.0 };
        let place = self.jump(target, wanted, wanted < was);
        def.denormalize(0, place)
    }

    /// Moves a jumping control to `wanted`, unless the reaction jumped it
    /// less than a third of a second ago (D1223). What the operator does is
    /// never held back, and `home` lets a switch go back early: half a
    /// flash is not another one.
    fn jump(&mut self, target: f32, wanted: f32, home: bool) -> f32 {
        let moved = (target - self.base).abs() > f32::EPSILON;
        self.base = target;
        let place = match self.place {
            Some(place) if (place - wanted).abs() < 0.5 => place,
            Some(place) if !moved && !home && self.rested < REST => place,
            Some(_) if !home => {
                self.rested = 0.0;
                wanted
            }
            Some(_) | None => wanted,
        };
        self.place = Some(place);
        place
    }

    /// Whether a bang is pressed by this push.
    pub(super) fn pressed(&mut self, push: Push) -> bool {
        let due = push.fired && self.rested >= REST;
        if due {
            self.rested = 0.0;
        }
        due
    }

    /// Works out what the shader sees from the control's own `output`,
    /// after its own smoothing has run (D1219).
    pub(super) fn settle(
        &mut self,
        def: &ControlDef,
        output: &Values,
        target: &Values,
        push: Push,
    ) {
        self.output = *output;
        match def.kind {
            ControlKind::Slider(Mode::Plain | Mode::Smooth)
            | ControlKind::Knob(Mode::Plain | Mode::Smooth)
            | ControlKind::Xy(Mode::Plain | Mode::Smooth)
            | ControlKind::Color { .. }
            | ControlKind::Toggle { smooth: true } => {
                for (i, own) in output.iter().enumerate().take(def.dims()) {
                    self.output[i] = self.pushed(def, i, *own, push.by);
                }
                self.shown = self.output;
            }
            ControlKind::Toggle { smooth: false } => {
                self.output[0] = self.switch(def, target[0], push);
                self.shown = self.output;
            }
            // Pushed on the way in: a rate, an option, a press.
            ControlKind::Slider(Mode::Speed | Mode::Traveler)
            | ControlKind::Knob(Mode::Speed | Mode::Traveler)
            | ControlKind::Xy(Mode::Speed | Mode::Traveler)
            | ControlKind::Dropdown { .. } => {}
            ControlKind::Bang(_) => self.shown = self.output,
        }
    }
}

/// `value` moved toward `to` for `dt` seconds: with `attack` on the way up
/// and `release` on the way down, each the time that covers 95 % of the way.
/// Solved over the step, so halving `dt` and stepping twice is the same.
fn follow_to(value: f32, to: f32, attack: f32, release: f32, dt: f32) -> f32 {
    let time = if to > value { attack } else { release };
    if time <= 0.0 {
        return to;
    }
    let next = to + (value - to) * (-SETTLED * dt / time).exp();
    // A tail nobody can see ends, and with it the last trace of a push.
    if (next - to).abs() < 1.0e-4 { to } else { next }
}

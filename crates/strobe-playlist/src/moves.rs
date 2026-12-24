// ============================================================================
// Module:       strobe_playlist::moves
// Description:  Control moves recorded into a cue: the lanes a playlist file
//               holds, the value of one at a time, and the thinning that
//               turns a hand on a slider into a few points.
//
// Dependencies: None.
// ============================================================================

//! Recorded control moves (D1300).
//!
//! A cue can carry a [`CueMoves`]: for each control the operator moved while
//! recording, a [`Lane`] of points in time since the cue started. The app
//! records and replays them (`strobe_app::show::moves`); this module knows
//! nothing of controls beyond "up to three numbers".
//!
//! # Time
//!
//! A recording counts in seconds or in beats ([`TimeBase`], D1301). Between
//! two points a value runs straight from one to the other; two points at the
//! same time are a jump. Before a lane's first point the control is the
//! cue's own, and after the last one it stays there, or the whole recording
//! starts over after [`CueMoves::length`] ([`MovesEnd`], D1303).
//!
//! # Thinning
//!
//! [`Thinner`] keeps the points of a line that passes within a tolerance of
//! every sample it is given, deciding as they arrive: from the last point
//! kept, the slopes that would pass every sample since are an interval, and
//! the first sample outside it ends the segment at the one before. It holds
//! no samples, so an hour of recording costs what it keeps (D1302).

use std::collections::BTreeMap;

/// The most numbers a control has.
pub const MAX_VALUES: usize = 3;

/// How far a recorded slider may be from where the operator had it, as a
/// share of its range.
pub const TOLERANCE: f64 = 0.005;

/// The part of [`TOLERANCE`] left for rounding the numbers in the file.
const ROUNDING: f64 = 0.0005;

/// Points a lane may have before it is thinned again, twice as coarsely until
/// half are left: a hand that never stops for a whole set must not make a file
/// nobody can open.
pub const MAX_POINTS: usize = 2000;

/// What a recording's times count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimeBase {
    /// Seconds since the cue started.
    #[default]
    Seconds,
    /// Beats since the cue started.
    Beats,
}

/// What a recording does when it runs out before its cue does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MovesEnd {
    /// Each control stays at its last point.
    #[default]
    Hold,
    /// The recording starts over.
    Loop,
}

/// Which of a scene's two sets of controls a lane moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Bank {
    /// The scene's own.
    Scene,
    /// The output's (brightness, hue, mirror): the meta controls.
    Output,
}

/// One point of a lane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Move {
    /// When, in the recording's [`TimeBase`].
    pub at: f64,
    /// The value, in the control's own units; unused places are zero.
    pub value: [f32; MAX_VALUES],
}

/// One control's moves, in order of time.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lane {
    /// How many numbers a value has: 0 for a button, whose points are
    /// presses, to 3 for a colour.
    pub values: usize,
    /// The points, by time.
    pub points: Vec<Move>,
}

/// Everything recorded into one cue.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CueMoves {
    /// What the times count.
    pub base: TimeBase,
    /// How long the recording ran, which is where a loop starts over.
    pub length: f64,
    /// What happens after that.
    pub end: MovesEnd,
    /// The scene's controls, by name.
    pub controls: BTreeMap<String, Lane>,
    /// The output's controls, by name.
    pub output: BTreeMap<String, Lane>,
}

impl Lane {
    /// Points at or before `at`.
    fn passed(&self, at: f64) -> usize {
        self.points.partition_point(|point| point.at <= at)
    }

    /// The value at `at`, or `None` before the first point. `stepped` holds
    /// each point until the next, for a control with nothing between two
    /// values. Allocates nothing.
    pub fn at(&self, at: f64, stepped: bool) -> Option<[f32; MAX_VALUES]> {
        let next = self.passed(at);
        let from = self.points.get(next.checked_sub(1)?)?;
        let Some(to) = self.points.get(next).filter(|_| !stepped) else {
            return Some(from.value);
        };
        let span = to.at - from.at;
        if span <= 0.0 {
            return Some(from.value);
        }
        let along = ((at - from.at) / span) as f32;
        let mut value = from.value;
        for (value, to) in value.iter_mut().zip(to.value) {
            *value += (to - *value) * along;
        }
        Some(value)
    }
}

impl CueMoves {
    /// Whether nothing is recorded.
    pub fn is_empty(&self) -> bool {
        self.controls.is_empty() && self.output.is_empty()
    }

    /// How many controls have a lane.
    pub fn lanes(&self) -> usize {
        self.controls.len() + self.output.len()
    }

    /// The lanes of one bank.
    pub fn bank(&self, bank: Bank) -> &BTreeMap<String, Lane> {
        match bank {
            Bank::Scene => &self.controls,
            Bank::Output => &self.output,
        }
    }

    /// The lanes of one bank, to change.
    pub fn bank_mut(&mut self, bank: Bank) -> &mut BTreeMap<String, Lane> {
        match bank {
            Bank::Scene => &mut self.controls,
            Bank::Output => &mut self.output,
        }
    }

    /// Where in the recording `position` in the cue is, and how many times
    /// it has started over by then.
    pub fn phase(&self, position: f64) -> (u64, f64) {
        match self.end {
            MovesEnd::Loop if self.length > 0.0 && position > 0.0 => {
                let pass = (position / self.length).floor();
                (pass as u64, position - pass * self.length)
            }
            MovesEnd::Loop | MovesEnd::Hold => (0, position),
        }
    }

    /// How many of `lane`'s points the cue has gone past at `position`, over
    /// every time round. The difference between two frames is the presses
    /// due in the second.
    pub fn passed(&self, lane: &Lane, position: f64) -> u64 {
        let (pass, at) = self.phase(position);
        let round = lane.points.partition_point(|point| point.at < self.length) as u64;
        pass * round + lane.passed(at) as u64
    }

    /// Puts what `newer` recorded into this: a control it has replaces that
    /// control's lane whole, every other lane stays, and the longer length
    /// is kept (D1302). Both must count the same [`TimeBase`].
    pub fn absorb(&mut self, newer: CueMoves) {
        self.controls.extend(newer.controls);
        self.output.extend(newer.output);
        self.length = self.length.max(newer.length);
    }
}

/// How one control is thinned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// Runs between its points: how wide each of its numbers' range is.
    /// Places past the control's own are zero.
    Line([f32; MAX_VALUES]),
    /// Jumps from one value to the next.
    Steps,
    /// Has no value; each sample is a press.
    Presses,
}

/// Turns samples into a [`Lane`]. See the module docs.
#[derive(Debug, Clone)]
pub struct Thinner {
    values: usize,
    shape: Shape,
    /// How far the line may pass from a sample, by place.
    tolerance: [f64; MAX_VALUES],
    points: Vec<Move>,
    /// The last sample, where the running segment would end.
    candidate: Option<Move>,
    /// The slopes that pass every sample since the last point.
    low: [f64; MAX_VALUES],
    high: [f64; MAX_VALUES],
}

const OPEN_LOW: [f64; MAX_VALUES] = [f64::NEG_INFINITY; MAX_VALUES];
const OPEN_HIGH: [f64; MAX_VALUES] = [f64::INFINITY; MAX_VALUES];

impl Thinner {
    /// For a control of `values` numbers.
    pub fn new(values: usize, shape: Shape) -> Self {
        let tolerance = match shape {
            Shape::Line(range) => range.map(|r| f64::from(r.abs()) * (TOLERANCE - ROUNDING)),
            Shape::Steps | Shape::Presses => [0.0; MAX_VALUES],
        };
        Self {
            values: values.min(MAX_VALUES),
            shape,
            tolerance,
            points: Vec::new(),
            candidate: None,
            low: OPEN_LOW,
            high: OPEN_HIGH,
        }
    }

    /// Takes the control's `value` at `at`. A time before the last sample's
    /// (a show put back on its schedule) counts as the last sample's.
    pub fn push(&mut self, at: f64, value: [f32; MAX_VALUES]) {
        self.take(at, value);
        if self.points.len() <= MAX_POINTS || !matches!(self.shape, Shape::Line(_)) {
            return;
        }
        // Past the control's whole range a line is two points, so this ends.
        for _ in 0..=(1.0 / TOLERANCE) as u32 {
            if self.points.len() <= MAX_POINTS / 2 {
                return;
            }
            let kept = std::mem::take(&mut self.points);
            let last = self.candidate.take();
            self.tolerance = self.tolerance.map(|t| t * 2.0);
            (self.low, self.high) = (OPEN_LOW, OPEN_HIGH);
            for point in kept.into_iter().chain(last) {
                self.take(point.at, point.value);
            }
        }
    }

    fn take(&mut self, at: f64, value: [f32; MAX_VALUES]) {
        let Some(anchor) = self.points.last().copied() else {
            self.points.push(Move { at, value });
            return;
        };
        let at = at.max(self.candidate.map_or(anchor.at, |sample| sample.at));
        match self.shape {
            Shape::Presses => {
                self.points.push(Move { at, value });
                return;
            }
            Shape::Steps => {
                if value != anchor.value {
                    self.jump(Move { at, value });
                }
                return;
            }
            Shape::Line(_) => {}
        }
        let span = at - anchor.at;
        if span <= 0.0 {
            if value != anchor.value {
                self.jump(Move { at, value });
            }
            return;
        }
        let slope =
            |i: usize, by: f64| (f64::from(value[i]) + by - f64::from(anchor.value[i])) / span;
        if let Some(sample) = self.candidate
            && (0..self.values).any(|i| !(self.low[i]..=self.high[i]).contains(&slope(i, 0.0)))
        {
            // The line to here would miss a sample: it ends at the last one,
            // and the next starts there.
            self.points.push(sample);
            self.candidate = None;
            (self.low, self.high) = (OPEN_LOW, OPEN_HIGH);
            self.take(at, value);
            return;
        }
        for i in 0..self.values {
            self.low[i] = self.low[i].max(slope(i, -self.tolerance[i]));
            self.high[i] = self.high[i].min(slope(i, self.tolerance[i]));
        }
        self.candidate = Some(Move { at, value });
    }

    /// Adds a point; a third at one time takes the second's place.
    fn jump(&mut self, point: Move) {
        push_distinct(&mut self.points, point);
    }

    /// The lane, its numbers rounded for the file: times to a hundredth,
    /// values to a two-thousandth of the range or better.
    pub fn finish(mut self) -> Lane {
        self.points.extend(self.candidate.take());
        let places = match self.shape {
            Shape::Line(range) => range.map(|r| decimals(f64::from(r.abs()) * ROUNDING)),
            Shape::Steps | Shape::Presses => [3; MAX_VALUES],
        };
        let mut points: Vec<Move> = Vec::with_capacity(self.points.len());
        for point in &self.points {
            let mut value = [0.0; MAX_VALUES];
            for i in 0..self.values {
                value[i] = round(f64::from(point.value[i]), places[i]) as f32;
            }
            let point = Move {
                at: round(point.at, 2),
                value,
            };
            if points.last() != Some(&point) {
                push_distinct(&mut points, point);
            }
        }
        Lane {
            values: self.values,
            points,
        }
    }
}

/// Adds `point`, in place of the last when the last two are at its time.
fn push_distinct(points: &mut Vec<Move>, point: Move) {
    if let [.., before, last] = points.as_mut_slice()
        && before.at >= point.at
    {
        *last = point;
        return;
    }
    points.push(point);
}

/// Decimal places that keep a number within `error`.
fn decimals(error: f64) -> i32 {
    const MOST: i32 = 7;
    if error > 0.0 {
        ((-(error * 2.0).log10()).ceil() as i32).clamp(0, MOST)
    } else {
        MOST
    }
}

fn round(number: f64, places: i32) -> f64 {
    let scale = 10.0_f64.powi(places);
    (number * scale).round() / scale
}

/// `length` in beats as whole bars, up, so a loop stays on the bar.
pub fn whole_bars(beats: f64) -> f64 {
    let bar = f64::from(crate::duration::BEATS_PER_BAR);
    ((beats / bar - 1.0e-6).ceil().max(1.0)) * bar
}

/// Seconds rounded as the file writes them, up, so no point is past them.
pub fn whole_hundredths(seconds: f64) -> f64 {
    (seconds * 100.0 - 1.0e-6).ceil().max(1.0) / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    fn one(value: f32) -> [f32; MAX_VALUES] {
        [value, 0.0, 0.0]
    }

    fn slider(range: f32) -> Thinner {
        Thinner::new(1, Shape::Line(one(range)))
    }

    fn lane(points: &[(f64, f32)]) -> Lane {
        Lane {
            values: 1,
            points: points
                .iter()
                .map(|(at, value)| Move {
                    at: *at,
                    value: one(*value),
                })
                .collect(),
        }
    }

    #[test]
    fn a_slow_straight_sweep_is_two_points() {
        let mut thin = slider(2.0);
        for frame in 0..=1800 {
            let t = f64::from(frame) / 60.0;
            thin.push(t, one((t / 15.0) as f32));
        }
        let lane = thin.finish();
        assert_eq!(
            lane.points,
            super::tests::lane(&[(0.0, 0.0), (30.0, 2.0)]).points,
            "1801 samples of a straight line"
        );
    }

    #[test]
    fn a_curved_sweep_is_a_few_points_and_never_past_the_tolerance() -> Result<()> {
        let curve = |t: f64| (1.0 + (t * 0.7).sin()) as f32 * 5.0;
        let mut thin = slider(10.0);
        let times: Vec<f64> = (0..=1200).map(|frame| f64::from(frame) / 60.0).collect();
        for t in &times {
            thin.push(*t, one(curve(*t)));
        }
        let lane = thin.finish();
        assert!(
            lane.points.len() < 60,
            "20 s of a sine: {} points",
            lane.points.len()
        );
        for t in &times {
            let [value, ..] = lane
                .at(*t, false)
                .ok_or_else(|| anyhow!("no value at {t}"))?;
            // A hundredth of a second of the fastest slope is the time's
            // own rounding.
            let slack = 0.005 * 5.0 * 0.7 + 1e-3;
            assert!(
                (value - curve(*t)).abs() <= 10.0 * TOLERANCE as f32 + slack,
                "at {t}: {value} for {}",
                curve(*t)
            );
        }
        Ok(())
    }

    #[test]
    fn a_jump_keeps_both_its_ends() -> Result<()> {
        let mut thin = slider(1.0);
        thin.push(0.0, one(0.2));
        thin.push(4.0, one(0.2));
        thin.push(4.016, one(0.9));
        thin.push(8.0, one(0.9));
        let lane = thin.finish();
        assert_eq!(lane.points.len(), 4, "{:?}", lane.points);
        let at = |t| {
            lane.at(t, false)
                .map(|v| v[0])
                .ok_or_else(|| anyhow!("{t}"))
        };
        assert!((at(3.9)? - 0.2).abs() < 1e-4, "still before the jump");
        assert!((at(4.1)? - 0.9).abs() < 1e-4, "there after it");
        Ok(())
    }

    #[test]
    fn steps_and_presses_keep_every_change_and_nothing_else() {
        let mut toggle = Thinner::new(1, Shape::Steps);
        for (t, v) in [(0.0, 1.0), (1.0, 1.0), (2.0, 0.0), (3.0, 0.0), (4.0, 1.0)] {
            toggle.push(t, one(v));
        }
        let times: Vec<f64> = toggle.finish().points.iter().map(|p| p.at).collect();
        assert_eq!(times, [0.0, 2.0, 4.0], "only the flips");
        let mut bang = Thinner::new(0, Shape::Presses);
        for t in [0.5, 0.5, 1.5] {
            bang.push(t, one(0.0));
        }
        assert_eq!(bang.finish().points.len(), 2, "one press at one time");
    }

    #[test]
    fn a_hand_that_never_stops_is_thinned_harder_instead_of_growing_for_ever() {
        let mut thin = slider(1.0);
        for frame in 0..60_000_u32 {
            let shake = (frame.wrapping_mul(2_654_435_761) >> 16) as f32 / 65_535.0;
            thin.push(f64::from(frame) / 60.0, one(shake));
            assert!(
                thin.points.len() <= MAX_POINTS + 1,
                "{} points at frame {frame}",
                thin.points.len()
            );
        }
    }

    #[test]
    fn values_run_between_points_and_stop_at_the_ends() {
        let lane = lane(&[(2.0, 0.0), (4.0, 1.0), (4.0, 3.0)]);
        assert_eq!(lane.at(1.9, false), None, "the cue's own before the first");
        assert_eq!(lane.at(3.0, false), Some(one(0.5)), "half way");
        assert_eq!(lane.at(3.0, true), Some(one(0.0)), "a step waits");
        assert_eq!(lane.at(4.0, false), Some(one(3.0)), "a jump lands at once");
        assert_eq!(lane.at(99.0, false), Some(one(3.0)), "held after the last");
    }

    #[test]
    fn a_loop_starts_over_and_counts_its_presses_each_time_round() {
        let mut moves = CueMoves {
            length: 4.0,
            end: MovesEnd::Loop,
            ..CueMoves::default()
        };
        let presses = lane(&[(1.0, 0.0), (3.0, 0.0)]);
        assert_eq!(moves.phase(9.0), (2, 1.0), "the third time round");
        assert_eq!(moves.passed(&presses, 9.0), 5, "two, two and one");
        moves.end = MovesEnd::Hold;
        assert_eq!(moves.phase(9.0), (0, 9.0), "a hold runs on");
        assert_eq!(moves.passed(&presses, 9.0), 2, "and presses no more");
    }

    #[test]
    fn recording_a_control_again_replaces_its_lane_and_no_other() {
        let mut moves = CueMoves {
            length: 8.0,
            ..CueMoves::default()
        };
        moves.controls.insert("zoom".into(), lane(&[(0.0, 1.0)]));
        moves.controls.insert("glow".into(), lane(&[(0.0, 2.0)]));
        let mut newer = CueMoves {
            length: 5.0,
            ..CueMoves::default()
        };
        newer.controls.insert("zoom".into(), lane(&[(3.0, 0.5)]));
        moves.absorb(newer);
        assert_eq!(
            moves.controls.get("zoom"),
            Some(&lane(&[(3.0, 0.5)])),
            "new"
        );
        assert_eq!(
            moves.controls.get("glow"),
            Some(&lane(&[(0.0, 2.0)])),
            "kept"
        );
        assert!((moves.length - 8.0).abs() < 1e-9, "the longer of the two");
    }

    #[test]
    fn a_loop_in_beats_ends_on_a_bar() {
        assert_eq!(whole_bars(0.2), 4.0, "at least one");
        assert_eq!(whole_bars(8.0), 8.0, "already whole");
        assert_eq!(whole_bars(8.1), 12.0, "up");
    }
}

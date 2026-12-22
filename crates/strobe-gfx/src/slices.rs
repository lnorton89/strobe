// ============================================================================
// Module:       strobe_gfx::slices
// Description:  A frame drawn in slices behind a playing scene: how many
//               pixels the next step may shade, learnt from the GPU time the
//               last ones took, and the timer that says when they are done.
//
// Dependencies: crate::gl (Gl, TimerQuery, Fence); crate::caps (Caps)
// ============================================================================

//! Drawing behind a show without holding it up (G-15, D1177).
//!
//! The GPU runs one queue in order, so the playing scene's next frame waits
//! for everything queued before it. A wall-clock budget on the CPU does not
//! see that: queueing a frame that takes the GPU 400 ms returns at once. So
//! work for something that is not on the output goes in **steps**, by two
//! rules:
//!
//! 1. **Nothing is queued while the last step is not done.** [`SliceTimer`]
//!    puts a timer query and a fence behind each step and polls them, never
//!    waiting.
//! 2. **A step is sized by what the GPU took for the ones before.**
//!    [`Pacer`] keeps a cost per pixel for each unit of the frame (a pass, or
//!    the mip levels built after it) and grants as many pixels as fit the
//!    step's budget. A pass is a full-screen triangle, so a slice of it is
//!    the same draw under a scissor box: the frame that comes out is the one
//!    a whole draw gives, bit for bit, and one frame of a scene that costs
//!    400 ms can be spread over a hundred.
//!
//! A step can still be done long after the query says it took: the driver was
//! finishing a program for its first draw. The query is right about the GPU, so
//! the cost is what it says.
//!
//! What is not known is approached from below: a pass never drawn gets a
//! small probe, and until it has been drawn once from edge to edge no slice
//! is more than a sixteenth of it, since a cheap sky says nothing of the
//! street under it. After that the dearest slice of the frame before is what
//! it is expected to cost.

use crate::caps::Caps;
use crate::gl::{Fence, FenceStatus, Gl, TimerQuery};
use std::time::{Duration, Instant};

/// What one step may queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    /// GPU time a step may take.
    pub gpu: Duration,
    /// Pixels a step may shade of passes whose cost is not known.
    pub probe: u64,
    /// The most pixels in one slice of a pass that has not been drawn once
    /// from edge to edge, or a sixteenth of it if that is more.
    pub first: u64,
    /// Passes never drawn before may share a step. Not behind a show: some
    /// drivers finish a program at its first draw, on a thread of their own
    /// and with the queue waiting (up to 1.4 s on an RX 580, D1177). Nothing
    /// here can split that, but no two of them meet.
    pub share_probes: bool,
}

impl Budget {
    /// Behind a playing scene: small probes, so that even a shader a
    /// thousand times dearer than usual costs a fraction of a frame.
    pub const fn live(gpu: Duration) -> Self {
        Self {
            gpu,
            probe: 1 << 14,
            first: 1 << 16,
            share_probes: false,
        }
    }

    /// With nothing on the output to hold up: a frame of the thumbnail's
    /// size may go whole at once.
    pub const fn idle(gpu: Duration) -> Self {
        Self {
            gpu,
            probe: 1 << 18,
            first: 1 << 19,
            share_probes: true,
        }
    }
}

/// What a finished step cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cost {
    /// The GPU time a timer query measured.
    Measured(Duration),
    /// No timer on this context: it was done when first looked at.
    Quick,
    /// No timer on this context: it was not done at the first look, and this
    /// long passed until it was, whatever else the GPU did meanwhile.
    Within(Duration),
}

/// A pass or its mip levels.
#[derive(Debug, Clone, Copy, Default)]
struct Unit {
    /// Nanoseconds a pixel at the last measurement; `None` before the first.
    rate: Option<f64>,
    /// The dearest slice of the frame being drawn, and of the last whole one.
    peak: f64,
    last_peak: f64,
    /// It has been drawn from edge to edge.
    whole: bool,
}

/// Slices of one unit in the step being queued.
#[derive(Debug, Clone, Copy)]
struct Drawn {
    unit: usize,
    area: u64,
    /// The rate it was expected to cost.
    rate: f64,
    /// It reached the unit's edge.
    whole: bool,
}

/// How many pixels the next step may shade. Arithmetic only: no GL, no
/// clock.
#[derive(Debug)]
pub struct Pacer {
    units: Vec<Unit>,
    budget: Budget,
    step: Vec<Drawn>,
    /// Nanoseconds the step is expected to take.
    expected: f64,
    /// Pixels in the step whose cost is not known.
    unknown: u64,
    spent: Duration,
}

/// The least worth a draw of its own once a step holds something: 64 x 64.
const SLIVER: u64 = 1 << 12;

/// The smallest slice, 8 x 8: what a step gets when even that is too dear.
const SMALLEST: u64 = 64;

impl Pacer {
    /// For a frame of `passes` passes.
    pub fn new(passes: usize) -> Self {
        Self {
            units: vec![Unit::default(); passes * 2],
            budget: Budget::idle(Duration::ZERO),
            step: Vec::with_capacity(passes * 2),
            expected: 0.0,
            unknown: 0,
            spent: Duration::ZERO,
        }
    }

    /// The unit of pass `index`'s draw, and of its mip levels.
    pub(crate) fn units_of(index: usize) -> (usize, usize) {
        (index * 2, index * 2 + 1)
    }

    /// Starts a step. The last one's cost must have been told
    /// ([`Self::took`]) first.
    pub fn begin(&mut self, budget: Budget) {
        self.budget = budget;
        self.step.clear();
        self.expected = 0.0;
        self.unknown = 0;
    }

    /// Whether the step holds any work.
    pub fn holds_work(&self) -> bool {
        !self.step.is_empty()
    }

    /// How many of the `left` pixels of `unit`, `total` in all, the step may
    /// still take; 0 ends the step. A step that holds nothing always gets
    /// some, so a slow machine still gets there.
    pub fn grant(&self, unit: usize, left: u64, total: u64) -> u64 {
        let Some(known) = self.units.get(unit) else {
            return left;
        };
        let Some(rate) = known.rate else {
            // Measured apart from what is known, or neither would be.
            if self.expected > 0.0 {
                return 0;
            }
            if !self.budget.share_probes && self.step.iter().any(|drawn| drawn.unit != unit) {
                return 0;
            }
            return left.min(self.budget.probe.saturating_sub(self.unknown));
        };
        if self.unknown > 0 {
            return 0;
        }
        let room = self.budget.gpu.as_nanos() as f64 - self.expected;
        let mut fit = (room.max(0.0) / rate.max(known.last_peak)) as u64;
        if !known.whole {
            let had: u64 = self
                .step
                .iter()
                .filter(|drawn| drawn.unit == unit)
                .map(|drawn| drawn.area)
                .sum();
            fit = fit.min(self.budget.first.max(total / 16).saturating_sub(had));
        }
        if fit >= left {
            left
        } else if self.step.is_empty() {
            fit.max(SMALLEST).min(left)
        } else if fit < SLIVER {
            0
        } else {
            fit
        }
    }

    /// `area` pixels of `unit` are in the step; `whole` when they reach its
    /// edge.
    pub fn drew(&mut self, unit: usize, area: u64, whole: bool) {
        let rate = self
            .units
            .get(unit)
            .and_then(|known| known.rate.map(|rate| rate.max(known.last_peak)));
        match rate {
            Some(rate) => self.expected += rate * area as f64,
            None => self.unknown += area,
        }
        self.step.push(Drawn {
            unit,
            area,
            rate: rate.unwrap_or(0.0),
            whole,
        });
    }

    /// The step is done and cost `cost`: what each of its units is expected
    /// to cost from here.
    pub fn took(&mut self, cost: Cost) {
        let took = match cost {
            Cost::Measured(took) | Cost::Within(took) => took.as_nanos() as f64,
            Cost::Quick if self.unknown > 0 => self.budget.gpu.as_nanos() as f64 / 4.0,
            Cost::Quick => self.expected / 2.0,
        };
        self.spent += Duration::from_nanos(took as u64);
        for drawn in &self.step {
            let Some(unit) = self.units.get_mut(drawn.unit) else {
                continue;
            };
            let rate = if self.unknown > 0 {
                took / self.unknown as f64
            } else if self.expected > 0.0 {
                drawn.rate * took / self.expected
            } else {
                drawn.rate
            }
            // A free pixel would make the next grant infinite.
            .max(1.0e-3);
            unit.rate = Some(rate);
            unit.peak = unit.peak.max(rate);
            if drawn.whole {
                unit.last_peak = std::mem::take(&mut unit.peak);
                unit.whole = true;
            }
        }
        self.step.clear();
    }

    /// The GPU time of every step so far.
    pub fn spent(&self) -> Duration {
        self.spent
    }
}

/// The next slice of a `size` target drawn up to `(x, y)`: a box of at most
/// `area` pixels, or 8 x 8 if that is more, on 8-pixel edges so that no 2x2
/// block a derivative is taken over is split.
pub(crate) fn next_box([width, height]: [i32; 2], [x, y]: [i32; 2], area: u64) -> [i32; 4] {
    const EDGE: i32 = 8;
    let down = |pixels: u64| i32::try_from(pixels).unwrap_or(i32::MAX) / EDGE * EDGE;
    if x == 0 && area >= width.max(1) as u64 * EDGE as u64 {
        let rows = down(area / width.max(1) as u64);
        return [0, y, width, rows.min(height - y)];
    }
    let columns = down(area / EDGE as u64).max(EDGE);
    [x, y, columns.min(width - x), EDGE.min(height - y)]
}

/// Says when a step is done and what it cost, without ever waiting: a timer
/// query where the context has one, and a fence, which also gets the step
/// submitted, where it does not.
#[derive(Debug)]
pub struct SliceTimer {
    gl: Gl,
    query: Option<TimerQuery>,
    check_disjoint: bool,
    pending: Option<Pending>,
}

#[derive(Debug)]
struct Pending {
    fence: Option<Fence>,
    since: Instant,
    looks: u32,
}

impl SliceTimer {
    /// A timer on `gl`.
    pub fn new(gl: &Gl, caps: &Caps) -> Self {
        let query = caps
            .info
            .gpu_timer
            .then(|| gl.timer_query())
            .and_then(Result::ok);
        Self {
            gl: gl.clone(),
            query,
            check_disjoint: caps.info.parsed.2,
            pending: None,
        }
    }

    /// Before a step's first draw. No other timer query may be open.
    pub fn begin(&self) {
        if let Some(query) = self.query.as_ref() {
            self.gl.begin_timer(query);
        }
    }

    /// After a step's last draw: submits it.
    pub fn end(&mut self, now: Instant) {
        if self.query.is_some() {
            self.gl.end_timer();
        }
        self.pending = Some(Pending {
            fence: self.gl.fence().ok(),
            since: now,
            looks: 0,
        });
    }

    /// Whether a step is still with the GPU, as of the last [`Self::poll`].
    pub fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    /// The cost of the step in flight once the GPU is done with it.
    pub fn poll(&mut self, now: Instant) -> Option<Cost> {
        let pending = self.pending.as_mut()?;
        pending.looks += 1;
        if let Some(fence) = pending.fence.as_ref()
            && self.gl.fence_status(fence) == FenceStatus::Pending
        {
            return None;
        }
        let unmeasured = if pending.looks == 1 {
            Cost::Quick
        } else {
            Cost::Within(now.saturating_duration_since(pending.since))
        };
        let cost = match self.query.as_ref() {
            Some(query) => {
                if !self.gl.timer_ready(query) {
                    return None;
                }
                let took = Duration::from_nanos(u64::from(self.gl.timer_nanoseconds(query)));
                if self.check_disjoint && self.gl.gpu_disjoint() {
                    unmeasured
                } else {
                    Cost::Measured(took)
                }
            }
            None => unmeasured,
        };
        self.pending = None;
        Some(cost)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn behind_a_show_no_two_programs_are_drawn_first_in_one_step() -> anyhow::Result<()> {
        for (budget, shared) in [
            (LIVE, false),
            (Budget::idle(Duration::from_millis(30)), true),
        ] {
            let mut pacer = Pacer::new(2);
            pacer.begin(budget);
            assert_eq!(pacer.grant(0, 100, 100), 100, "a small pass whole");
            pacer.drew(0, 100, true);
            assert_eq!(
                pacer.grant(2, 100, 100) > 0,
                shared,
                "the next one's first draw"
            );
        }
        Ok(())
    }

    const LIVE: Budget = Budget::live(Duration::from_millis(4));

    /// A frame of passes, each its size and nanoseconds a pixel in the lower
    /// and the upper half.
    struct Frame(Vec<(u64, f64, f64)>);

    impl Frame {
        fn cost(&self, pass: usize, from: u64, area: u64) -> f64 {
            let Some((total, low, high)) = self.0.get(pass).copied() else {
                return 0.0;
            };
            let half = total / 2;
            let below = half.saturating_sub(from).min(area);
            below as f64 * low + (area - below) as f64 * high
        }
    }

    /// Draws `frames` frames in steps and returns each step's GPU
    /// milliseconds.
    fn run(frame: &Frame, budget: Budget, frames: u32) -> Vec<f64> {
        let mut pacer = Pacer::new(frame.0.len());
        let (mut pass, mut from, mut done, mut steps) = (0, 0_u64, 0, Vec::new());
        while done < frames && steps.len() < 100_000 {
            pacer.begin(budget);
            let mut cost = 0.0;
            while done < frames {
                let total = frame.0.get(pass).map_or(0, |pass| pass.0);
                let (unit, _) = Pacer::units_of(pass);
                let area = pacer.grant(unit, total - from, total);
                if area == 0 {
                    break;
                }
                cost += frame.cost(pass, from, area);
                from += area;
                pacer.drew(unit, area, from == total);
                if from == total {
                    from = 0;
                    pass += 1;
                }
                if pass == frame.0.len() {
                    pass = 0;
                    done += 1;
                }
            }
            pacer.took(Cost::Measured(Duration::from_nanos(cost as u64)));
            steps.push(cost / 1.0e6);
        }
        steps
    }

    fn worst(steps: &[f64]) -> f64 {
        steps.iter().copied().fold(0.0, f64::max)
    }

    #[test]
    fn a_heavy_frame_is_cut_into_steps_that_fit() -> anyhow::Result<()> {
        // Three 1920x1080 passes at 133 ms each, the T480's night street.
        let full = 1920 * 1080;
        let frame = Frame(vec![(full, 64.0, 64.0); 3]);
        let steps = run(&frame, LIVE, 2);
        assert!(
            worst(&steps) < 4.5,
            "no step over its 4 ms, the worst took {}",
            worst(&steps)
        );
        let total: f64 = steps.iter().sum();
        assert!((total - 796.0).abs() < 2.0, "all of it was drawn: {total}");
        assert!(steps.len() < 260, "and near the budget: {}", steps.len());
        Ok(())
    }

    #[test]
    fn a_dear_half_after_a_cheap_one_is_not_a_long_step() -> anyhow::Result<()> {
        let full = 1920 * 1080;
        // The first frame goes from 1 to 120 ns a pixel half-way: nothing
        // can know that beforehand, and a sixteenth of the pass is the most
        // it costs.
        let frame = Frame(vec![(full, 1.0, 120.0)]);
        let steps = run(&frame, LIVE, 3);
        assert!(worst(&steps) < 16.0, "the worst took {}", worst(&steps));
        // From the second frame on it is known.
        let over = steps.iter().filter(|ms| **ms > 5.0).count();
        assert!(over <= 1, "{over} steps over budget");
        Ok(())
    }

    #[test]
    fn cheap_frames_share_a_step_once_their_cost_is_known() -> anyhow::Result<()> {
        // A 320x180 scene of three passes at 5 ns a pixel: 0.9 ms a frame.
        let frame = Frame(vec![(320 * 180, 5.0, 5.0); 3]);
        let steps = run(&frame, LIVE, 90);
        assert!(worst(&steps) < 4.5, "{}", worst(&steps));
        assert!(steps.len() < 32, "about four a step: {}", steps.len());
        // With nothing to hold up the first frame goes in one or two.
        let idle = run(&frame, Budget::idle(Duration::from_millis(30)), 90);
        assert!(idle.len() <= 5, "{}", idle.len());
        Ok(())
    }

    #[test]
    fn without_a_timer_a_step_grows_while_quick_and_shrinks_when_late() -> anyhow::Result<()> {
        let mut pacer = Pacer::new(1);
        let total = 1920 * 1080;
        let mut sizes = Vec::new();
        for cost in [
            Cost::Quick,
            Cost::Quick,
            Cost::Within(Duration::from_millis(33)),
        ] {
            pacer.begin(LIVE);
            let area = pacer.grant(0, total, total);
            pacer.drew(0, area, false);
            pacer.took(cost);
            sizes.push(area);
        }
        pacer.begin(LIVE);
        sizes.push(pacer.grant(0, total, total));
        assert!(
            matches!(sizes.as_slice(), [a, b, c, d] if a < b && b < c && d < c),
            "{sizes:?}"
        );
        Ok(())
    }

    #[test]
    fn boxes_cover_a_target_once_on_even_edges() -> anyhow::Result<()> {
        for size in [[1, 1], [10, 10], [320, 180], [1919, 1081]] {
            for area in [1_u64, 64, 5000, 70_000, 1 << 40] {
                let [width, height] = size;
                let mut seen = vec![0_u8; (width * height) as usize];
                let (mut at, mut turns) = ([0, 0], 0);
                while at[1] < height && turns < 1_000_000 {
                    let [x, y, w, h] = next_box(size, at, area);
                    anyhow::ensure!(w > 0 && h > 0, "an empty box at {at:?} of {size:?}");
                    assert!(x % 8 == 0 && y % 8 == 0, "{x},{y} splits a block");
                    for row in y..y + h {
                        for column in x..x + w {
                            if let Some(count) = seen.get_mut((row * width + column) as usize) {
                                *count += 1;
                            }
                        }
                    }
                    at = if x + w >= width {
                        [0, y + h]
                    } else {
                        [x + w, y]
                    };
                    turns += 1;
                }
                assert!(
                    seen.iter().all(|count| *count == 1),
                    "{size:?} by {area}: every pixel once"
                );
            }
        }
        Ok(())
    }
}

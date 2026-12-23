// ============================================================================
// Module:       strobe_app::behind
// Description:  Drawing something that is not on the output while a scene
//               plays: when its next step may be queued, and how much GPU
//               time the show leaves it.
//
// Dependencies: std (time); strobe-gfx (the pacer and its timer)
// ============================================================================

//! Work behind a show (G-15, D1177): the thumbnail pass and the browser's
//! preview.
//!
//! Both draw whole scenes on the context the show plays on, so the show's
//! next frame waits for what they queue. [`Behind`] holds one such scene to
//! [`strobe_gfx::slices`]' rules: a step is queued only once the GPU is done
//! with the last one, at most one per output frame, and it is as big as the
//! time the GPU took for the ones before says fits [`step_budget`].

use std::time::{Duration, Instant};
use strobe_gfx::gl::Gl;
use strobe_gfx::slices::{Budget, Pacer, SliceTimer};
use strobe_gfx::{Caps, ScenePlayer};

/// The most GPU time a step may take while a scene is live on a visible
/// output: half of a 60 fps frame, which only a light show leaves.
pub const LIVE_STEP: Duration = Duration::from_millis(8);

/// The least it gets however little the show leaves, so that it ends.
pub const LEAST_STEP: Duration = Duration::from_millis(1);

/// What a step may take while the output is hidden or shows nothing.
pub const IDLE_STEP: Duration = Duration::from_millis(30);

/// This thread's time a step of **building** a scene behind a live one may
/// take (its programs, its targets; G-15, D1117): a quarter of a 60 fps
/// frame. With nothing live it is [`IDLE_STEP`].
pub const LIVE_BUILD: Duration = Duration::from_millis(4);

/// A step not done by then is worth a line in a debug log.
const LONG_STEP: Duration = Duration::from_millis(100);

/// GPU time for a step behind a scene that takes `gpu_ms` of each frame's
/// `budget_ms`: half of what is left, between [`LEAST_STEP`] and
/// [`LIVE_STEP`]. The other half is for what the two together cost more.
/// Where the GPU cannot be timed, half of [`LIVE_STEP`].
pub fn live_step(budget_ms: f32, gpu_ms: Option<f32>) -> Duration {
    let Some(gpu_ms) = gpu_ms else {
        return LIVE_STEP / 2;
    };
    let spare = (budget_ms - gpu_ms).max(0.0) / 2.0;
    Duration::try_from_secs_f32(spare / 1000.0)
        .unwrap_or(LEAST_STEP)
        .clamp(LEAST_STEP, LIVE_STEP)
}

/// The budget of a step: [`live_step`]'s while a scene is live on a visible
/// output, [`IDLE_STEP`] otherwise.
pub fn step_budget(live: bool, budget_ms: f32, gpu_ms: Option<f32>) -> Budget {
    if live {
        Budget::live(live_step(budget_ms, gpu_ms))
    } else {
        Budget::idle(IDLE_STEP)
    }
}

/// Whether there is a picture that a stall would hold: a `scene` plays, and
/// somebody has it, on an output that is `shown`, over Spout or NDI (`shared`),
/// or in a `headset`. The one rule for all work behind a show (D1205).
pub fn picture_is_live(scene: bool, shown: bool, shared: bool, headset: bool) -> bool {
    scene && (shown || shared || headset)
}

/// Whether a step may be queued: never while the GPU still has the last one
/// (`waiting`), and behind a live scene once per output frame, `frame` being
/// that frame's number (`None` with nothing live) and `last` the one the
/// last step was queued in.
pub fn may_queue(waiting: bool, frame: Option<u64>, last: Option<u64>) -> bool {
    !waiting && (frame.is_none() || frame != last)
}

/// One scene drawn behind the show.
#[derive(Debug)]
pub struct Behind {
    pacer: Pacer,
    timer: SliceTimer,
    last: Option<u64>,
    /// When the last step's calls began, and how long they took.
    queued: (Instant, Duration),
}

impl Behind {
    /// For `player`.
    pub fn new(gl: &Gl, caps: &Caps, player: &ScenePlayer) -> Self {
        Self {
            pacer: Pacer::new(player.pass_count()),
            timer: SliceTimer::new(gl, caps),
            last: None,
            queued: (Instant::now(), Duration::ZERO),
        }
    }

    /// Looks whether the GPU is done with the last step, without waiting, and
    /// says whether the next may be queued now ([`may_queue`]).
    pub fn ready(&mut self, now: Instant, frame: Option<u64>) -> bool {
        if let Some(cost) = self.timer.poll(now) {
            self.pacer.took(cost);
            // Which a long step was: work the GPU measured, or a driver
            // finishing a program for its first draw, which neither the
            // calls nor the query show (D1177).
            let (began, calls) = self.queued;
            let done = now.saturating_duration_since(began);
            if done > LONG_STEP {
                log::debug!(
                    "behind the show: a step was done after {:.1} ms, {:.1} of them in its calls; \
                     its cost is taken as {cost:?}",
                    done.as_secs_f64() * 1000.0,
                    calls.as_secs_f64() * 1000.0
                );
            }
        }
        may_queue(self.timer.waiting(), frame, self.last)
    }

    /// Queues what `draw` draws as one step. Only after [`Self::ready`] said
    /// yes.
    pub fn step(&mut self, budget: Budget, frame: Option<u64>, draw: impl FnOnce(&mut Pacer)) {
        self.last = frame;
        let began = Instant::now();
        self.pacer.begin(budget);
        self.timer.begin();
        draw(&mut self.pacer);
        let ended = Instant::now();
        self.timer.end(ended);
        self.queued = (began, ended.saturating_duration_since(began));
    }

    /// Whether the GPU may still be at the last step at `now`: it is not known
    /// to be done, and was queued lately. Nobody asks after the preview of a
    /// minimised window, whose last step would look unfinished for ever.
    pub fn in_flight(&self, now: Instant) -> bool {
        self.timer.waiting()
            && now.saturating_duration_since(self.queued.0) < crate::recovery::IN_FLIGHT_TIME
    }

    /// The GPU time of every step that is done.
    pub fn spent(&self) -> Duration {
        self.pacer.spent()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_gets_half_of_what_the_show_leaves() -> anyhow::Result<()> {
        assert_eq!(live_step(16.6, Some(0.3)), LIVE_STEP, "a light show");
        assert_eq!(live_step(16.6, Some(30.0)), LEAST_STEP, "none to spare");
        let some = live_step(16.0, Some(12.0));
        assert!(
            some > LEAST_STEP && some < LIVE_STEP,
            "half of 4 ms: {some:?}"
        );
        assert_eq!(live_step(16.6, None), LIVE_STEP / 2, "not known");
        assert_eq!(live_step(f32::NAN, Some(1.0)), LEAST_STEP, "no number");
        assert_eq!(step_budget(false, 16.6, Some(30.0)).gpu, IDLE_STEP, "idle");
        Ok(())
    }

    #[test]
    fn a_feed_or_a_headset_is_a_picture_though_the_output_is_hidden() -> anyhow::Result<()> {
        assert!(picture_is_live(true, true, false, false), "the output");
        assert!(picture_is_live(true, false, true, false), "a feed");
        assert!(picture_is_live(true, false, false, true), "a headset");
        assert!(!picture_is_live(true, false, false, false), "nobody has it");
        assert!(!picture_is_live(false, true, true, true), "nothing plays");
        Ok(())
    }

    #[test]
    fn nothing_is_queued_while_the_gpu_has_the_last_step() -> anyhow::Result<()> {
        assert!(!may_queue(true, None, None), "idle, still busy");
        assert!(!may_queue(true, Some(8), Some(7)), "live, still busy");
        assert!(may_queue(false, None, None), "idle, done");
        assert!(may_queue(false, Some(8), Some(7)), "a new output frame");
        assert!(!may_queue(false, Some(8), Some(8)), "one step a frame");
        Ok(())
    }
}

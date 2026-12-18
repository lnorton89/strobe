// ============================================================================
// Module:       strobe_app::pacing
// Description:  Notices that the shown output's swap does not wait for the
//               display, and paces the window itself when it does not.
//
// Dependencies: std only
// ============================================================================

//! A swap that does not block is paced by Strobe (R-21).
//!
//! The shown output asks for a redraw every [`crate::app`]'s `OUTPUT_PERIOD`
//! (6.9 ms) and relies on the swap waiting for the display to keep that to
//! the refresh rate. A driver whose control panel says "vertical sync off",
//! or a compositor that does not block, still returns `Ok` from
//! `set_swap_interval`, and the window then renders at up to 144 fps on a
//! 60 Hz projector: twice the GPU work and heat on an old laptop, with no
//! missed refresh to show for it.
//!
//! [`SwapPacer`] times the swaps. When the median interval over
//! [`WINDOW`] frames is under [`TOO_FAST`] of the display's period, the swap
//! is not pacing and [`SwapPacer::paced`] says so until the next re-check,
//! a minute later. Nothing here allocates: the intervals live in an array.

use std::time::{Duration, Instant};

/// Swaps timed before the median is judged.
pub const WINDOW: usize = 120;

/// A median under this fraction of the display period means the swap does
/// not wait for the display.
pub const TOO_FAST: f32 = 0.6;

/// How long a verdict stands before the swap is timed again.
pub const RECHECK: Duration = Duration::from_secs(60);

/// Whether swaps `interval_ms` apart on average are too quick for a display
/// whose period is `period_ms`.
#[must_use]
pub fn swap_is_unpaced(median_ms: f32, period_ms: f32) -> bool {
    period_ms.is_finite() && period_ms > 0.0 && median_ms < period_ms * TOO_FAST
}

/// Times the output's swaps and says whether Strobe must pace them.
#[derive(Debug)]
pub struct SwapPacer {
    last: Option<Instant>,
    intervals: [f32; WINDOW],
    filled: usize,
    paced: bool,
    judged_at: Option<Instant>,
}

impl Default for SwapPacer {
    fn default() -> Self {
        Self {
            last: None,
            intervals: [0.0; WINDOW],
            filled: 0,
            paced: false,
            judged_at: None,
        }
    }
}

impl SwapPacer {
    /// Whether the window is paced by Strobe because the swap is not.
    #[must_use]
    pub fn paced(&self) -> bool {
        self.paced
    }

    /// Notes a swap at `now` against a display period of `period_ms`.
    /// Returns `Some(paced)` when this swap completed a judgement.
    pub fn swapped(&mut self, now: Instant, period_ms: f32) -> Option<bool> {
        if self.paced
            && self
                .judged_at
                .is_some_and(|at| now.saturating_duration_since(at) >= RECHECK)
        {
            // Our own pacing hides what the swap does: time it unpaced again.
            self.paced = false;
            self.filled = 0;
            self.last = None;
        }
        let last = self.last.replace(now)?;
        if self.paced {
            return None;
        }
        let ms = now.saturating_duration_since(last).as_secs_f32() * 1000.0;
        if let Some(slot) = self.intervals.get_mut(self.filled) {
            *slot = ms;
        }
        self.filled += 1;
        if self.filled < WINDOW {
            return None;
        }
        self.filled = 0;
        let mut sorted = self.intervals;
        sorted.sort_by(f32::total_cmp);
        let median = sorted.get(WINDOW / 2).copied().unwrap_or(0.0);
        self.paced = swap_is_unpaced(median, period_ms);
        self.judged_at = Some(now);
        Some(self.paced)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds `count` swaps `step_ms` apart; returns the last verdict.
    fn feed(pacer: &mut SwapPacer, start: Instant, step_ms: f32, count: usize) -> Option<bool> {
        let mut verdict = None;
        for n in 0..count {
            let at = start + Duration::from_secs_f32(step_ms * n as f32 / 1000.0);
            if let Some(v) = pacer.swapped(at, 16.7) {
                verdict = Some(v);
            }
        }
        verdict
    }

    #[test]
    fn swaps_at_the_redraw_cap_against_a_sixty_hertz_display_are_paced_by_strobe() {
        assert!(swap_is_unpaced(6.9, 16.7), "6.9 ms is 0.41 of 16.7 ms");
        assert!(
            !swap_is_unpaced(16.6, 16.7),
            "a blocking swap is left alone"
        );
        assert!(
            !swap_is_unpaced(11.0, 16.7),
            "0.66 is a slow scene, not a bad swap"
        );
        assert!(!swap_is_unpaced(5.0, 0.0), "no known period, no verdict");
        let mut pacer = SwapPacer::default();
        let verdict = feed(&mut pacer, Instant::now(), 6.9, WINDOW + 2);
        assert_eq!(verdict, Some(true), "a median of 6.9 ms is judged unpaced");
        assert!(pacer.paced(), "so Strobe paces the window");
    }

    #[test]
    fn a_swap_that_waits_for_the_display_is_never_paced_and_a_verdict_is_rechecked() {
        let mut pacer = SwapPacer::default();
        let start = Instant::now();
        assert_eq!(
            feed(&mut pacer, start, 16.7, WINDOW + 2),
            Some(false),
            "16.7 ms swaps are the display's own"
        );
        assert!(!pacer.paced(), "nothing to pace");
        let mut pacer = SwapPacer::default();
        feed(&mut pacer, start, 6.9, WINDOW + 2);
        assert!(pacer.paced(), "judged unpaced");
        // A minute later the swap is timed again, with Strobe's pacing off.
        let later = start + RECHECK + Duration::from_secs(1);
        pacer.swapped(later, 16.7);
        assert!(!pacer.paced(), "the verdict was dropped to be re-checked");
    }
}

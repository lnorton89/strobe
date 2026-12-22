// ============================================================================
// Module:       strobe_gfx::silence
// Description:  How long a driver that compiles in the background has gone
//               without finishing one more of a scene's programs.
//
// Dependencies: std (time)
// ============================================================================

//! When a build is overdue (D1164).
//!
//! A program's completion is polled, and a completion that never comes would
//! hold up whatever is queued behind the scene for the rest of the run. This
//! counts the time between polls with the same programs unfinished; the player
//! asks it at each poll. It is apart from the player, which reads no clock
//! because a browser has none.

use std::time::{Duration, Instant};

/// How long a driver that compiles in the background may go without
/// finishing one more of a scene's programs before the build is overdue: the
/// link helper's own limit ([`crate::helper::TIMED_OUT`], D1164).
pub const COMPLETION_LIMIT: Duration = Duration::from_secs(120);

/// The most one poll counts for: a build that nobody polled for an hour (its
/// host was busy, the laptop slept) has not been silent for an hour.
const SILENCE_STEP: Duration = Duration::from_secs(1);

/// Time gone by with the same programs unfinished.
#[derive(Debug, Default)]
pub(crate) struct Silence {
    unfinished: usize,
    waited: Duration,
    polled: Option<Instant>,
}

impl Silence {
    /// [`Self::poll_at`] now. No time goes by in the browser, which has no
    /// clock to read and where nothing asks.
    pub(crate) fn poll(&mut self, unfinished: usize) -> Duration {
        if cfg!(target_arch = "wasm32") {
            return Duration::ZERO;
        }
        self.poll_at(unfinished, Instant::now())
    }

    /// Counts the time since the last poll, or starts over when a program
    /// has finished since. How long it has been.
    fn poll_at(&mut self, unfinished: usize, now: Instant) -> Duration {
        if unfinished == self.unfinished {
            let step = self.polled.map_or(Duration::ZERO, |before| {
                now.saturating_duration_since(before)
            });
            self.waited += step.min(SILENCE_STEP);
        } else {
            self.unfinished = unfinished;
            self.waited = Duration::ZERO;
        }
        self.polled = Some(now);
        self.waited
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_counts_time_polled_and_starts_over_when_a_program_finishes() {
        let zero = Instant::now();
        let at = |ms: u64| zero + Duration::from_millis(ms);
        let mut silence = Silence::default();
        assert_eq!(silence.poll_at(3, at(0)), Duration::ZERO, "the first look");
        assert_eq!(
            silence.poll_at(3, at(400)),
            Duration::from_millis(400),
            "still three"
        );
        assert_eq!(silence.poll_at(2, at(800)), Duration::ZERO, "one finished");
        assert_eq!(
            silence.poll_at(2, at(3_600_800)),
            Duration::from_secs(1),
            "an hour nobody polled is not an hour of silence"
        );
    }
}

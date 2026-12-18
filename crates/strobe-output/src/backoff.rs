// ============================================================================
// Module:       strobe_output::backoff
// Description:  The schedule on which a failed sender is opened again: one
//               second, then double each miss, never longer than thirty.
//
// Dependencies: std::time
// ============================================================================

//! Reopening a sender that failed (D570, backlog M-09).
//!
//! D570 says a failed output is reopened by the host after a backoff. The
//! host calls [`Backoff::due`] once a frame while a sender is down; it
//! answers `true` when it is time to try again. A try that fails is
//! reported with [`Backoff::missed`], which doubles the wait; one that
//! works with [`Backoff::recovered`], which starts the next outage over at
//! one second. The clock is passed in, so a test drives it without sleeping,
//! and nothing here allocates.

use std::time::{Duration, Instant};

/// The wait before the first try of an outage.
pub const FIRST: Duration = Duration::from_secs(1);

/// The longest wait between two tries.
pub const CEILING: Duration = Duration::from_secs(30);

/// When a down sender is next tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    wait: Duration,
    next: Option<Instant>,
}

impl Default for Backoff {
    fn default() -> Self {
        Self::new()
    }
}

impl Backoff {
    /// A schedule with no outage in progress.
    pub const fn new() -> Self {
        Self {
            wait: FIRST,
            next: None,
        }
    }

    /// Whether a try is due at `now`. The first call of an outage starts the
    /// wait and answers `false`, so a failure is never retried in the same
    /// frame that found it.
    pub fn due(&mut self, now: Instant) -> bool {
        match self.next {
            None => {
                self.next = Some(now + self.wait);
                false
            }
            Some(at) => now >= at,
        }
    }

    /// The try at `now` failed: wait twice as long, up to [`CEILING`].
    pub fn missed(&mut self, now: Instant) {
        self.wait = (self.wait * 2).min(CEILING);
        self.next = Some(now + self.wait);
    }

    /// The sender is back (or was turned off or renamed): the next outage
    /// starts again at [`FIRST`].
    pub fn recovered(&mut self) {
        *self = Self::new();
    }

    /// The wait after the last miss, for a test and for the log.
    pub const fn wait(&self) -> Duration {
        self.wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn the_wait_doubles_from_one_second_to_thirty_and_stays() -> Result<()> {
        let start = Instant::now();
        let mut backoff = Backoff::new();
        assert!(
            !backoff.due(start),
            "an outage found now is not retried now"
        );
        assert!(
            !backoff.due(start + Duration::from_millis(900)),
            "not before the first second"
        );
        let mut now = start + FIRST;
        assert!(backoff.due(now), "due after one second");
        let mut waits = Vec::new();
        for _ in 0..7 {
            backoff.missed(now);
            waits.push(backoff.wait().as_secs());
            assert!(!backoff.due(now), "a miss waits again");
            now += backoff.wait();
            assert!(backoff.due(now), "due once the wait has passed");
        }
        assert_eq!(
            waits,
            [2, 4, 8, 16, 30, 30, 30],
            "doubling, capped at thirty seconds"
        );
        Ok(())
    }

    #[test]
    fn a_recovery_starts_the_next_outage_over() -> Result<()> {
        let start = Instant::now();
        let mut backoff = Backoff::new();
        backoff.due(start);
        backoff.missed(start + FIRST);
        backoff.recovered();
        assert_eq!(backoff.wait(), FIRST, "back to one second");
        assert!(!backoff.due(start + Duration::from_secs(100)), "re-armed");
        Ok(())
    }
}

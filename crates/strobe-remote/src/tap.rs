// ============================================================================
// Module:       strobe_remote::tap
// Description:  Places a phone's timed gestures on the host's clock (L-18),
//               keeping the phone's own intervals.
//
// Dependencies: std
// ============================================================================

//! A phone's tap of tempo is timed on the phone (L-18).
//!
//! A tap reaches the host after Wi-Fi, a socket read and a queue, and those
//! delays differ from tap to tap by tens of milliseconds, which is a few BPM
//! at 120. The page therefore sends the time of the tap on its own monotonic
//! clock beside the command, and the host fixes one offset between the two
//! clocks at the first tap of a run: later taps are placed at that offset
//! plus the phone's time, so the gaps between them are exactly the phone's.
//! Only the first tap's own delay shifts the whole run, which moves the beat
//! grid, never the tempo.

use std::time::{Duration, Instant};

/// A run of taps ends when the next is this long after the last, or when
/// the clocks disagree by more than [`MAX_SKEW`]: a fresh offset is taken.
/// The tempo estimator forgets taps after 2.5 s; this is a little longer.
const RUN_GAP_MS: f64 = 3_000.0;

/// How far a placed tap may be from the moment it arrived before the offset
/// is taken again: a phone clock that paused (a suspended page) or a
/// stalled link must not put a tap seconds in the past or future.
const MAX_SKEW: Duration = Duration::from_secs(2);

/// One connection's mapping from its phone's clock to the host's.
#[derive(Debug, Default)]
pub struct TapClock {
    /// The phone's time of the run's first tap, and when that tap arrived.
    anchor: Option<(f64, Instant)>,
    /// The phone's time of the last tap placed.
    last_ms: f64,
}

impl TapClock {
    /// Where a tap the phone timed at `phone_ms` happened on the host's
    /// clock, given it arrived at `arrived`.
    pub fn place(&mut self, phone_ms: f64, arrived: Instant) -> Instant {
        let fresh = match self.anchor {
            None => true,
            Some(_) => phone_ms < self.last_ms || phone_ms - self.last_ms > RUN_GAP_MS,
        };
        if fresh {
            self.anchor = Some((phone_ms, arrived));
        }
        self.last_ms = phone_ms;
        let (anchor_ms, anchor_at) = self.anchor.unwrap_or((phone_ms, arrived));
        let placed = place_from(anchor_ms, anchor_at, phone_ms);
        let skew = placed
            .checked_duration_since(arrived)
            .or_else(|| arrived.checked_duration_since(placed))
            .unwrap_or_default();
        if skew > MAX_SKEW {
            self.anchor = Some((phone_ms, arrived));
            return arrived;
        }
        placed
    }
}

/// `anchor_at` moved by the phone's time since `anchor_ms`.
fn place_from(anchor_ms: f64, anchor_at: Instant, phone_ms: f64) -> Instant {
    let delta = (phone_ms - anchor_ms) / 1000.0;
    if delta >= 0.0 {
        anchor_at
            .checked_add(Duration::from_secs_f64(delta))
            .unwrap_or(anchor_at)
    } else {
        anchor_at
            .checked_sub(Duration::from_secs_f64(-delta))
            .unwrap_or(anchor_at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn taps_half_a_second_apart_keep_their_gaps_whatever_their_arrival() -> Result<()> {
        let start = Instant::now();
        let mut clock = TapClock::default();
        // Arrival delays of 5, 80, 20, 140 and 1 ms after each tap.
        let delays = [5.0, 80.0, 20.0, 140.0, 1.0];
        let placed: Vec<Instant> = delays
            .iter()
            .enumerate()
            .map(|(n, delay)| {
                let phone = 10_000.0 + 500.0 * n as f64;
                let arrived = start + Duration::from_secs_f64((500.0 * n as f64 + delay) / 1000.0);
                clock.place(phone, arrived)
            })
            .collect();
        for pair in placed.windows(2) {
            let gap = pair[1].duration_since(pair[0]);
            assert!(
                (gap.as_secs_f64() - 0.5).abs() < 1e-6,
                "a gap of {gap:?} is not the phone's 500 ms"
            );
        }
        Ok(())
    }

    #[test]
    fn a_long_pause_starts_a_new_run_at_the_arrival() -> Result<()> {
        let start = Instant::now();
        let mut clock = TapClock::default();
        let _ = clock.place(1_000.0, start);
        let later = start + Duration::from_secs(60);
        let placed = clock.place(61_000.0 + 30.0, later);
        assert_eq!(placed, later, "the first tap of a run is when it arrived");
        Ok(())
    }

    #[test]
    fn a_clock_that_runs_away_is_not_believed() -> Result<()> {
        let start = Instant::now();
        let mut clock = TapClock::default();
        let _ = clock.place(1_000.0, start);
        // The phone says 2.4 s passed (inside a run) but the host saw 100 ms.
        let arrived = start + Duration::from_millis(100);
        let placed = clock.place(3_400.0, arrived);
        assert_eq!(
            placed, arrived,
            "placed at arrival once the skew is over 2 s"
        );
        Ok(())
    }
}

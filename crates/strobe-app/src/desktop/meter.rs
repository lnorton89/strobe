// ============================================================================
// Module:       strobe_app::desktop::meter
// Description:  The desktop controller's link meter: the bytes a second the
//               host sends and the time from input sent to the next frame.
//
// Dependencies: std::time
// ============================================================================

//! L-11 asks two numbers of the desktop remote: how long a click takes to
//! reach the controller's screen, and how many bytes a second the host
//! sends, idle and busy. The worker has both to hand, so it measures them
//! and hands a reading to the viewer every [`EVERY`] (D871).
//!
//! The lag is from a batch of input going out to the next frame of the
//! host's UI coming in. A host sends nothing for an unchanged frame (D870),
//! so on a still screen the next frame is the one the input made; on a
//! screen that animates by itself it may be an earlier one, and the
//! reading is then a floor, not the click's own time. Only the first frame
//! after a batch counts, and input sent while one is awaited waits with
//! it. Drawing the frame adds the controller's own frame, about 16 ms at
//! 60 Hz, which the reading does not include.

use std::time::{Duration, Instant};

/// How often a reading is taken.
pub(super) const EVERY: Duration = Duration::from_secs(10);

/// How many lag samples a reading keeps: about six a second for its ten
/// seconds, more than a person clicks.
const LAGS_KEPT: usize = 64;

/// The meter, owned by the worker of one connection.
#[derive(Debug)]
pub(super) struct Meter {
    since: Instant,
    bytes_since: u64,
    awaiting: Option<Instant>,
    lags: Vec<Duration>,
}

/// One reading: what the last [`EVERY`] carried.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Reading {
    /// Payload bytes a second the host sent, all messages.
    pub bytes_per_second: f64,
    /// Input sent to the next frame received: the median and the 90th
    /// percentile, with how many samples, when input went out. Not the
    /// worst: a move over a still part of the screen changes nothing, and
    /// its sample waits for whatever frame comes next.
    pub lag: Option<Lag>,
}

/// The lag part of a [`Reading`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Lag {
    pub median: Duration,
    pub p90: Duration,
    pub samples: usize,
}

impl Meter {
    /// A meter starting at `now`, with `bytes` already received.
    pub(super) fn new(now: Instant, bytes: u64) -> Self {
        Self {
            since: now,
            bytes_since: bytes,
            awaiting: None,
            lags: Vec::with_capacity(LAGS_KEPT),
        }
    }

    /// Input went out at `now`.
    pub(super) fn input_sent(&mut self, now: Instant) {
        if self.awaiting.is_none() {
            self.awaiting = Some(now);
        }
    }

    /// A frame of the host's UI came in at `now`.
    pub(super) fn frame(&mut self, now: Instant) {
        if let Some(sent) = self.awaiting.take()
            && self.lags.len() < LAGS_KEPT
        {
            self.lags.push(now.saturating_duration_since(sent));
        }
    }

    /// A reading, once [`EVERY`] has passed since the last; `bytes` is the
    /// connection's count so far. The next reading starts from here.
    pub(super) fn reading(&mut self, now: Instant, bytes: u64) -> Option<Reading> {
        let span = now.saturating_duration_since(self.since);
        if span < EVERY {
            return None;
        }
        let carried = bytes.saturating_sub(self.bytes_since);
        let lag = (!self.lags.is_empty()).then(|| {
            self.lags.sort_unstable();
            Lag {
                median: self
                    .lags
                    .get(self.lags.len() / 2)
                    .copied()
                    .unwrap_or_default(),
                p90: self
                    .lags
                    .get((self.lags.len() * 9).div_ceil(10).saturating_sub(1))
                    .copied()
                    .unwrap_or_default(),
                samples: self.lags.len(),
            }
        });
        self.since = now;
        self.bytes_since = bytes;
        self.lags.clear();
        Some(Reading {
            bytes_per_second: carried as f64 / span.as_secs_f64(),
            lag,
        })
    }
}

impl Reading {
    /// The viewer's and the log's line.
    pub(super) fn text(&self) -> String {
        let rate = if self.bytes_per_second >= 1024.0 * 1024.0 {
            format!("{:.1} MB/s", self.bytes_per_second / (1024.0 * 1024.0))
        } else if self.bytes_per_second >= 1024.0 {
            format!("{:.1} KB/s", self.bytes_per_second / 1024.0)
        } else {
            format!("{:.0} B/s", self.bytes_per_second)
        };
        match self.lag {
            Some(lag) => format!(
                "Link: {rate} \u{b7} input to frame {} ms median, 90% within {} ms ({} samples)",
                lag.median.as_millis(),
                lag.p90.as_millis(),
                lag.samples
            ),
            None => format!(
                "Link: {rate} \u{b7} no input in the last {} s",
                EVERY.as_secs()
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context as _, Result};

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_reading_waits_for_its_interval_and_counts_only_its_own_bytes() -> Result<()> {
        let start = Instant::now();
        let mut meter = Meter::new(start, 1_000);
        assert!(
            meter.reading(start + ms(9_999), 5_000).is_none(),
            "no reading before ten seconds"
        );
        let reading = meter
            .reading(start + EVERY, 1_000 + 10 * 512)
            .context("a reading at ten seconds")?;
        assert!(
            (reading.bytes_per_second - 512.0).abs() < 1e-6,
            "512 B/s, not {}",
            reading.bytes_per_second
        );
        assert_eq!(reading.lag, None, "no input, no lag");
        assert_eq!(
            reading.text(),
            "Link: 512 B/s \u{b7} no input in the last 10 s",
            "the idle line"
        );
        let next = meter
            .reading(start + EVERY * 2, 1_000 + 10 * 512)
            .context("the next reading")?;
        assert!(
            next.bytes_per_second.abs() < 1e-6,
            "the next reading starts from the last count"
        );
        Ok(())
    }

    #[test]
    fn the_lag_is_from_the_first_input_to_the_next_frame() -> Result<()> {
        let start = Instant::now();
        let mut meter = Meter::new(start, 0);
        meter.frame(start + ms(5));
        meter.input_sent(start + ms(100));
        meter.input_sent(start + ms(110));
        meter.frame(start + ms(130));
        meter.frame(start + ms(140));
        meter.input_sent(start + ms(200));
        meter.frame(start + ms(220));
        meter.input_sent(start + ms(300));
        meter.frame(start + ms(380));
        let reading = meter
            .reading(start + EVERY, 30 * 1024)
            .context("a reading")?;
        assert_eq!(
            reading.lag,
            Some(Lag {
                median: ms(30),
                p90: ms(80),
                samples: 3
            }),
            "a frame with no input before it is not a sample, and later input waits with the first"
        );
        assert_eq!(
            reading.text(),
            "Link: 3.0 KB/s \u{b7} input to frame 30 ms median, 90% within 80 ms (3 samples)",
            "the busy line"
        );
        Ok(())
    }

    #[test]
    fn samples_stop_at_the_kept_number() -> Result<()> {
        let start = Instant::now();
        let mut meter = Meter::new(start, 0);
        for step in 0..200 {
            meter.input_sent(start + ms(step * 10));
            meter.frame(start + ms(step * 10 + 5));
        }
        let reading = meter.reading(start + EVERY, 0).context("a reading")?;
        assert_eq!(
            reading.lag.map(|lag| lag.samples),
            Some(LAGS_KEPT),
            "the samples are bounded"
        );
        Ok(())
    }
}

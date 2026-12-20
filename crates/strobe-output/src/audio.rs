// ============================================================================
// Module:       strobe_output::audio
// Description:  Sound for a sender: a borrowed planar chunk, and the one
//               clock audio and picture are stamped from so a receiver can
//               keep them in step.
//
// Dependencies: std only
// ============================================================================

//! Sound and timecodes for a sender (D1100, D1101; backlog M-06).
//!
//! A sender that carries the sound is handed [`AudioChunk`]s: float samples,
//! planar (every sample of channel 0, then channel 1, and so on, which is NDI's
//! FLTP), at the sample rate and channel count the input device really has.
//! The chunk is lent for the length of one call; a sender that keeps it copies.
//!
//! **One clock.** NDI receivers line audio up with picture by their timecodes.
//! The SDK can make them up when a frame is submitted, but picture reaches a
//! sender two or three frames after it was drawn (the readback ring), so a
//! made-up stamp puts it later than the sound captured at the same moment.
//! Strobe stamps both itself: [`timecode`] turns the instant a thing happened
//! (the picture was drawn, the first sample was captured) into NDI's unit,
//! 100 ns since 1970, from one fixed pair of readings taken the first time
//! it is called.

use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// One piece of sound, lent to a sender for one call.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioChunk<'a> {
    /// Samples a second, as the input device delivers them.
    pub sample_rate: u32,
    /// Channels.
    pub channels: u16,
    /// Samples in each channel.
    pub frames: usize,
    /// When the first sample was captured, on this process's monotonic clock;
    /// `None` leaves the stamp to the SDK, which makes one up when the chunk is
    /// submitted (D1101).
    pub began: Option<Instant>,
    /// The samples, planar: channel 0's `frames`, then channel 1's, and on.
    pub planar: &'a [f32],
}

impl AudioChunk<'_> {
    /// Whether the numbers and the samples agree.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.sample_rate > 0
            && self.channels > 0
            && self.frames > 0
            && self
                .frames
                .checked_mul(usize::from(self.channels))
                .is_some_and(|samples| self.planar.len() == samples)
    }
}

/// Copies interleaved samples (frame after frame, a sample for each channel)
/// into `planar`, one channel after another. `planar` must hold as many
/// samples as `interleaved`; nothing is allocated.
pub fn deinterleave(interleaved: &[f32], channels: usize, planar: &mut [f32]) {
    let channels = channels.max(1);
    let frames = interleaved.len() / channels;
    for (at, frame) in interleaved.chunks_exact(channels).enumerate() {
        for (channel, sample) in frame.iter().enumerate() {
            if let Some(slot) = planar.get_mut(channel * frames + at) {
                *slot = *sample;
            }
        }
    }
}

/// The two readings the clock is built on: the moment it started on the
/// monotonic clock, and the same moment in 100 ns since 1970.
fn base() -> &'static (Instant, i64) {
    static BASE: OnceLock<(Instant, i64)> = OnceLock::new();
    BASE.get_or_init(|| {
        let ticks = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_nanos() / 100).unwrap_or(i64::MAX / 2)
            });
        (Instant::now(), ticks)
    })
}

/// The NDI timecode of `at`: 100 ns units since 1970, where the first call
/// fixed how the process's clock maps to the wall clock. An instant before
/// that first call counts as it.
#[must_use]
pub fn timecode(at: Instant) -> i64 {
    let (start, ticks) = base();
    let elapsed = at.saturating_duration_since(*start).as_nanos() / 100;
    ticks.saturating_add(i64::try_from(elapsed).unwrap_or(i64::MAX / 2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn interleaved_samples_become_planar_in_channel_order() {
        let interleaved = [1.0, 10.0, 2.0, 20.0, 3.0, 30.0];
        let mut planar = [0.0; 6];
        deinterleave(&interleaved, 2, &mut planar);
        assert_eq!(
            planar,
            [1.0, 2.0, 3.0, 10.0, 20.0, 30.0],
            "channel 0's samples, then channel 1's"
        );
    }

    #[test]
    fn a_chunk_is_whole_only_when_its_numbers_match_its_samples() {
        let samples = [0.0_f32; 8];
        fn chunk(channels: u16, frames: usize, data: &[f32]) -> AudioChunk<'_> {
            AudioChunk {
                sample_rate: 48_000,
                channels,
                frames,
                began: Some(Instant::now()),
                planar: data,
            }
        }
        assert!(chunk(2, 4, &samples).is_whole(), "2 x 4 is 8");
        assert!(!chunk(2, 3, &samples).is_whole(), "2 x 3 is not 8");
        assert!(!chunk(0, 4, &samples).is_whole(), "no channels");
        assert!(!chunk(2, 0, &[]).is_whole(), "no frames");
    }

    #[test]
    fn timecodes_keep_the_distance_between_instants() {
        // Fix the clock's start first: an instant before it counts as it.
        let _ = timecode(Instant::now());
        let start = Instant::now();
        let later = start + Duration::from_millis(250);
        let gap = timecode(later) - timecode(start);
        assert_eq!(gap, 2_500_000, "250 ms is 2.5 million 100 ns ticks");
        assert!(
            timecode(start) > 1_600_000_000 * 10_000_000,
            "it counts from 1970, as NDI's own do"
        );
    }
}

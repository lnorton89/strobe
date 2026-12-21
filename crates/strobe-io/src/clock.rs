// ============================================================================
// Module:       strobe_io::clock
// Description:  Tempo from MIDI clock: counts the 24-per-beat clock ticks a
//               DJ mixer or sequencer sends and reads a tempo and a running
//               state from them.
//
// Dependencies: std (time)
// ============================================================================

//! Tempo from MIDI clock (backlog P-20, D915).
//!
//! [`crate::message::parse`] drops system real-time messages on purpose, so
//! the 24-a-beat clock never floods the queue. A device's callback instead
//! feeds the bytes it drops to a [`ClockTracker`], which keeps a short ring
//! of tick times. The tempo is read over the last two beats, so one late
//! tick does not move it, and a clock that stops sending ticks reads as no
//! tempo after [`LOST_AFTER`]. A Stop message clears it at once.
//!
//! [`MidiClock`] is what the devices share: each device's callback feeds its
//! own tracker (two controllers never mix their ticks), and the app asks it
//! once a frame for the tempo to use. Settings > Audio > Tempo source says
//! whether the app does (P-20).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Clock ticks in a quarter note, fixed by the MIDI specification.
pub const TICKS_PER_BEAT: usize = 24;

/// Ticks the tempo is averaged over: two beats.
const WINDOW: usize = TICKS_PER_BEAT * 2;

/// A clock that has been quiet this long is gone.
pub const LOST_AFTER: Duration = Duration::from_millis(500);

/// System real-time status bytes.
const CLOCK: u8 = 0xF8;
const START: u8 = 0xFA;
const CONTINUE: u8 = 0xFB;
const STOP: u8 = 0xFC;
/// Song Position Pointer, a three-byte system common message.
pub const SONG_POSITION: u8 = 0xF2;

/// Reads a tempo from clock ticks.
#[derive(Clone, Debug, Default)]
pub struct ClockTracker {
    /// Tick times, a ring of the latest [`WINDOW`] + 1.
    ticks: Vec<Instant>,
    next: usize,
    running: bool,
    /// The beat in the bar a Start or Song Position named, until taken.
    sync: Option<f32>,
}

impl ClockTracker {
    /// Takes one real-time byte at `now`; anything else is ignored.
    pub fn byte(&mut self, status: u8, now: Instant) {
        match status {
            CLOCK => self.tick(now),
            // Start is the top of the song: a downbeat. Continue carries on
            // from where the beat was, so it names no position (P-20).
            START => {
                self.running = true;
                self.sync = Some(0.0);
            }
            CONTINUE => self.running = true,
            STOP => self.stop(),
            _ => {}
        }
    }

    /// One clock tick. After a gap long enough that the clock was gone, the
    /// count starts again: ticks from before a pause without a Stop (a cable
    /// pulled from the mixer, a sequencer that just went quiet) would be
    /// averaged with the ones after it, and 128 BPM would come back as 11
    /// for two beats.
    pub fn tick(&mut self, now: Instant) {
        let newest = match self.ticks.len() {
            0 => None,
            count => self.ticks.get((self.next + count - 1) % count),
        };
        if newest.is_some_and(|newest| now.saturating_duration_since(*newest) > LOST_AFTER) {
            self.ticks.clear();
            self.next = 0;
        }
        if self.ticks.len() <= WINDOW {
            self.ticks.push(now);
        } else if let Some(slot) = self.ticks.get_mut(self.next) {
            *slot = now;
        }
        self.next = (self.next + 1) % (WINDOW + 1);
    }

    /// A Song Position Pointer: `lsb` and `msb` count sixteenth notes, four
    /// to a beat, and the beat in the bar is what the grid needs.
    pub fn song_position(&mut self, lsb: u8, msb: u8) {
        let sixteenths = u16::from(lsb & 0x7F) | (u16::from(msb & 0x7F) << 7);
        self.sync = Some((f32::from(sixteenths) / 4.0).rem_euclid(4.0));
    }

    /// The beat in the bar to put the grid at, once per Start or Song
    /// Position.
    pub fn take_sync(&mut self) -> Option<f32> {
        self.sync.take()
    }

    /// Stop: the tempo is cleared with the ticks.
    pub fn stop(&mut self) {
        self.ticks.clear();
        self.next = 0;
        self.running = false;
    }

    /// Whether a Start or Continue came and no Stop since.
    pub fn running(&self) -> bool {
        self.running
    }

    /// The tempo in beats a minute, once there are two beats of ticks and
    /// the clock is still arriving at `now`.
    pub fn bpm(&self, now: Instant) -> Option<f32> {
        if self.ticks.len() <= WINDOW {
            return None;
        }
        let newest = self.next.checked_sub(1).unwrap_or(WINDOW);
        let oldest = self.next % (WINDOW + 1);
        let (newest, oldest) = (*self.ticks.get(newest)?, *self.ticks.get(oldest)?);
        if now.saturating_duration_since(newest) > LOST_AFTER {
            return None;
        }
        let span = newest.checked_duration_since(oldest)?.as_secs_f32();
        (span > 0.0).then(|| 60.0 * (WINDOW as f32 / TICKS_PER_BEAT as f32) / span)
    }
}

/// The clock of every open MIDI device, shared between the device callbacks
/// and the app.
#[derive(Clone, Debug, Default)]
pub struct MidiClock {
    devices: Arc<Mutex<HashMap<Arc<str>, ClockTracker>>>,
}

impl MidiClock {
    /// Takes a real-time byte from `device`. Called from the device's
    /// callback; a byte that is not clock, start, continue or stop does
    /// nothing.
    pub fn byte(&self, device: &Arc<str>, status: u8, now: Instant) {
        if !matches!(status, CLOCK | START | CONTINUE | STOP) {
            return;
        }
        self.devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(Arc::clone(device))
            .or_default()
            .byte(status, now);
    }

    /// Takes a Song Position Pointer from `device`.
    pub fn song_position(&self, device: &Arc<str>, lsb: u8, msb: u8) {
        self.devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(Arc::clone(device))
            .or_default()
            .song_position(lsb, msb);
    }

    /// The beat in the bar a Start or Song Position named since the last
    /// call, if any (P-20): the app puts the beat grid there.
    pub fn take_sync(&self) -> Option<f32> {
        self.devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values_mut()
            .find_map(ClockTracker::take_sync)
    }

    /// Forgets a device that closed: its clock is gone with it.
    pub fn forget(&self, device: &str) {
        self.devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(device);
    }

    /// The tempo of whichever device is sending a clock at `now`: the
    /// first by name if two do.
    pub fn bpm(&self, now: Instant) -> Option<f32> {
        let devices = self.devices.lock().unwrap_or_else(PoisonError::into_inner);
        devices
            .iter()
            .filter_map(|(name, tracker)| Some((name, tracker.bpm(now)?)))
            .min_by(|a, b| a.0.cmp(b.0))
            .map(|(_, bpm)| bpm)
    }

    /// Whether any device has sent Start (or Continue) and not Stop.
    pub fn running(&self) -> bool {
        self.devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(ClockTracker::running)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn feed(tracker: &mut ClockTracker, start: Instant, bpm: f32, ticks: usize) -> Instant {
        let gap = Duration::from_secs_f32(60.0 / bpm / TICKS_PER_BEAT as f32);
        let mut at = start;
        for _ in 0..ticks {
            tracker.byte(CLOCK, at);
            at += gap;
        }
        at
    }

    #[test]
    fn twenty_four_ticks_a_beat_at_128_reads_128_and_stop_clears_it() -> Result<()> {
        let mut tracker = ClockTracker::default();
        let start = Instant::now();
        let end = feed(&mut tracker, start, 128.0, TICKS_PER_BEAT * 4);
        let bpm = tracker
            .bpm(end)
            .ok_or_else(|| anyhow::anyhow!("no tempo"))?;
        assert!((bpm - 128.0).abs() < 0.3, "read {bpm}");
        tracker.byte(START, end);
        assert!(tracker.running(), "started");
        tracker.byte(STOP, end);
        assert!(tracker.bpm(end).is_none(), "stop clears the tempo");
        assert!(!tracker.running(), "and the running state");
        Ok(())
    }

    #[test]
    fn devices_keep_their_own_clocks_and_a_closed_one_is_forgotten() -> Result<()> {
        let shared = MidiClock::default();
        let (mixer, pad): (Arc<str>, Arc<str>) = (Arc::from("Mixer"), Arc::from("Pad"));
        let start = Instant::now();
        let gap = Duration::from_secs_f32(60.0 / 100.0 / TICKS_PER_BEAT as f32);
        let mut at = start;
        for _ in 0..TICKS_PER_BEAT * 4 {
            shared.byte(&mixer, CLOCK, at);
            // A stray byte that is not real-time changes nothing.
            shared.byte(&pad, 0x90, at);
            at += gap;
        }
        let bpm = shared.bpm(at).ok_or_else(|| anyhow::anyhow!("no tempo"))?;
        assert!((bpm - 100.0).abs() < 0.3, "the mixer's tempo, read {bpm}");
        shared.byte(&mixer, START, at);
        assert!(shared.running(), "the mixer started");
        shared.forget("Mixer");
        assert!(shared.bpm(at).is_none(), "its clock went with it");
        assert!(!shared.running(), "and its running state");
        Ok(())
    }

    #[test]
    fn start_and_song_position_name_a_beat_in_the_bar_and_continue_keeps_it() {
        let shared = MidiClock::default();
        let device: Arc<str> = Arc::from("Mixer");
        let now = Instant::now();
        shared.byte(&device, START, now);
        assert_eq!(shared.take_sync(), Some(0.0), "Start is a downbeat");
        assert_eq!(shared.take_sync(), None, "said once");
        // 22 sixteenths in is 5.5 beats: 1.5 into its bar.
        shared.song_position(&device, 22, 0);
        assert_eq!(shared.take_sync(), Some(1.5), "Song Position");
        shared.byte(&device, CONTINUE, now);
        assert_eq!(shared.take_sync(), None, "Continue keeps the phase");
        assert!(shared.running(), "but it does run");
    }

    #[test]
    fn a_clock_that_pauses_without_a_stop_comes_back_at_its_own_tempo() -> Result<()> {
        // Before the ring is full, just full, and wrapped at every place.
        for before in 1..=WINDOW * 2 + 3 {
            let mut tracker = ClockTracker::default();
            let end = feed(&mut tracker, Instant::now(), 128.0, before);
            let mut at = end + Duration::from_secs(10);
            for _ in 0..TICKS_PER_BEAT * 4 {
                tracker.byte(CLOCK, at);
                if let Some(bpm) = tracker.bpm(at) {
                    assert!(
                        (bpm - 128.0).abs() < 0.3,
                        "read {bpm} after {before} ticks and a ten second pause"
                    );
                }
                at += Duration::from_secs_f32(60.0 / 128.0 / TICKS_PER_BEAT as f32);
            }
            assert!(tracker.bpm(at).is_some(), "and there is a tempo again");
        }
        Ok(())
    }

    #[test]
    fn too_few_ticks_or_a_silent_clock_has_no_tempo() -> Result<()> {
        let mut tracker = ClockTracker::default();
        let start = Instant::now();
        let end = feed(&mut tracker, start, 120.0, TICKS_PER_BEAT);
        assert!(tracker.bpm(end).is_none(), "one beat is not enough");
        let end = feed(&mut tracker, end, 120.0, TICKS_PER_BEAT * 3);
        assert!(tracker.bpm(end).is_some(), "now there is");
        assert!(
            tracker.bpm(end + Duration::from_secs(2)).is_none(),
            "a clock that stopped arriving is gone"
        );
        Ok(())
    }
}

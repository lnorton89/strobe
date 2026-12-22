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

/// Clock ticks in a bar of four beats.
const TICKS_PER_BAR: usize = TICKS_PER_BEAT * 4;

/// Ticks looked at after a gap before the ones it lost are made up: half a
/// beat, over which a held-back batch has long been handed over.
const LAPSE_TICKS: usize = 12;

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
    /// The number, within the bar, of the next tick to come: named by a
    /// Start or Song Position and counted since (D1155).
    position: Option<usize>,
    /// The number and the time of the last tick counted while running.
    counted: Option<(usize, Instant)>,
    /// A gap between ticks being looked into.
    lapse: Option<Lapse>,
}

/// A gap in the ticks that may have been lost ones ([`ClockTracker::tick`]).
#[derive(Clone, Copy, Debug)]
struct Lapse {
    /// The last tick before the gap.
    since: Instant,
    /// The time between ticks until then, in seconds.
    period: f32,
    /// Ticks that have come since.
    came: usize,
    /// When half of [`LAPSE_TICKS`] had.
    middle: Instant,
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
                self.position = Some(0);
                self.counted = None;
                self.lapse = None;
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
        let newest = self.newest();
        if newest.is_some_and(|newest| now.saturating_duration_since(newest) > LOST_AFTER) {
            self.ticks.clear();
            self.next = 0;
            self.lapse = None;
            // The clock went on, or did not, unheard: where in the bar it is
            // now nobody has said. A place named since the last tick stands
            // (D1163).
            if self.counted.take().is_some() {
                self.position = None;
            }
        }
        // A stopped sequencer may go on sending ticks: they are its tempo,
        // and its position stays where it was.
        if self.running
            && let Some(position) = self.position
        {
            let position = (position + self.lost_ticks(now, newest)) % TICKS_PER_BAR;
            self.counted = Some((position, now));
            self.position = Some((position + 1) % TICKS_PER_BAR);
        }
        if self.ticks.len() <= WINDOW {
            self.ticks.push(now);
        } else if let Some(slot) = self.ticks.get_mut(self.next) {
            *slot = now;
        }
        self.next = (self.next + 1) % (WINDOW + 1);
    }

    /// When the last tick came.
    fn newest(&self) -> Option<Instant> {
        match self.ticks.len() {
            0 => None,
            count => self.ticks.get((self.next + count - 1) % count).copied(),
        }
    }

    /// The time between ticks over the window, once it is full.
    fn period(&self) -> Option<f32> {
        let oldest = self.ticks.get(self.next % (WINDOW + 1))?;
        let newest = self.newest()?;
        (self.ticks.len() > WINDOW)
            .then(|| newest.saturating_duration_since(*oldest).as_secs_f32() / WINDOW as f32)
    }

    /// Ticks to add to the place in the bar for ones that never came, as the
    /// tick at `now` arrives after `newest`. Each lost one is a 24th of a beat
    /// the count would stay behind by until the next Start.
    ///
    /// A long gap alone does not say that any was lost: a busy driver holds
    /// ticks back and then hands them over together. So the ticks after it are
    /// counted against the time that went by, for [`LAPSE_TICKS`], and only if
    /// they came at the pace from before the gap: a clock that slowed down
    /// has lost nothing (D1163).
    fn lost_ticks(&mut self, now: Instant, newest: Option<Instant>) -> usize {
        let Some(lapse) = self.lapse.as_mut() else {
            if let (Some(period), Some(newest)) = (self.period(), newest)
                && now.saturating_duration_since(newest).as_secs_f32() > 1.5 * period
            {
                self.lapse = Some(Lapse {
                    since: newest,
                    period,
                    came: 1,
                    middle: now,
                });
            }
            return 0;
        };
        lapse.came += 1;
        if lapse.came == LAPSE_TICKS / 2 {
            lapse.middle = now;
        }
        if lapse.came < LAPSE_TICKS {
            return 0;
        }
        let lapse = *lapse;
        self.lapse = None;
        let ticks =
            |from: Instant| now.saturating_duration_since(from).as_secs_f32() / lapse.period;
        let late_half = (LAPSE_TICKS - LAPSE_TICKS / 2) as f32;
        if (ticks(lapse.middle) - late_half).abs() > 0.1 * late_half {
            return 0;
        }
        (ticks(lapse.since).round() as usize).saturating_sub(LAPSE_TICKS)
    }

    /// A Song Position Pointer: `lsb` and `msb` count sixteenth notes, four
    /// to a beat, and the beat in the bar is what the grid needs.
    pub fn song_position(&mut self, lsb: u8, msb: u8) {
        let sixteenths = u16::from(lsb & 0x7F) | (u16::from(msb & 0x7F) << 7);
        self.sync = Some((f32::from(sixteenths) / 4.0).rem_euclid(4.0));
        self.position = Some(usize::from(sixteenths) * TICKS_PER_BEAT / 4 % TICKS_PER_BAR);
        self.counted = None;
        self.lapse = None;
    }

    /// Where in the bar the clock is at `now`, 0 to 4 beats: the ticks
    /// counted since a Start or Song Position, and the part of a tick gone by
    /// since the last. `None` before either, while stopped, and while the
    /// clock is not arriving.
    pub fn beat_in_bar(&self, now: Instant) -> Option<f32> {
        if !self.running {
            return None;
        }
        let bpm = self.bpm(now)?;
        let (tick, at) = self.counted?;
        let since = now.saturating_duration_since(at).as_secs_f32() * bpm / 60.0;
        Some((tick as f32 / TICKS_PER_BEAT as f32 + since).rem_euclid(4.0))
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
        self.counted = None;
        self.lapse = None;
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

    /// Where in the bar the clock whose tempo [`Self::bpm`] reads is at
    /// `now`, if a Start or Song Position has said (D1155).
    pub fn beat_in_bar(&self, now: Instant) -> Option<f32> {
        let devices = self.devices.lock().unwrap_or_else(PoisonError::into_inner);
        devices
            .iter()
            .filter(|(_, tracker)| tracker.bpm(now).is_some())
            .min_by(|a, b| a.0.cmp(b.0))
            .and_then(|(_, tracker)| tracker.beat_in_bar(now))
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
    fn the_place_in_the_bar_is_counted_from_start_through_a_stop_and_continue() -> Result<()> {
        let mut tracker = ClockTracker::default();
        let start = Instant::now();
        let end = feed(&mut tracker, start, 120.0, TICKS_PER_BEAT * 3);
        assert_eq!(tracker.beat_in_bar(end), None, "ticks alone name no bar");
        tracker.byte(START, end);
        // Nine and a half beats from Start: 1.5 into the third bar.
        let end = feed(&mut tracker, end, 120.0, TICKS_PER_BEAT * 19 / 2);
        let beat = tracker
            .beat_in_bar(end)
            .ok_or_else(|| anyhow::anyhow!("no place after Start"))?;
        assert!((beat - 1.5).abs() < 0.02, "1.5 beats into the bar: {beat}");
        // Stopped, its ticks go on; Continue carries on from where it was.
        tracker.byte(STOP, end);
        assert_eq!(tracker.beat_in_bar(end), None, "stopped is no place");
        let end = feed(&mut tracker, end, 120.0, TICKS_PER_BEAT * 5);
        tracker.byte(CONTINUE, end);
        let end = feed(&mut tracker, end, 120.0, TICKS_PER_BEAT);
        let beat = tracker
            .beat_in_bar(end)
            .ok_or_else(|| anyhow::anyhow!("no place after Continue"))?;
        assert!((beat - 2.5).abs() < 0.02, "a beat further on: {beat}");
        // Song Position: 22 sixteenths, 1.5 beats into its bar.
        tracker.song_position(22, 0);
        let end = feed(&mut tracker, end, 120.0, TICKS_PER_BEAT / 2);
        let beat = tracker
            .beat_in_bar(end)
            .ok_or_else(|| anyhow::anyhow!("no place after Song Position"))?;
        assert!((beat - 2.0).abs() < 0.02, "half a beat past 1.5: {beat}");
        Ok(())
    }

    #[test]
    fn a_clock_lost_without_a_stop_names_no_bar_until_it_is_told_again() -> Result<()> {
        let mut tracker = ClockTracker::default();
        tracker.byte(START, Instant::now());
        let end = feed(&mut tracker, Instant::now(), 128.0, TICKS_PER_BEAT * 6 + 7);
        assert!(tracker.beat_in_bar(end).is_some(), "it knows, mid-bar");
        // The cable is out for ten seconds; the mixer never stopped.
        let end = feed(
            &mut tracker,
            end + Duration::from_secs(10),
            128.0,
            TICKS_PER_BEAT * 8,
        );
        assert!(tracker.bpm(end).is_some(), "the tempo is back");
        assert_eq!(tracker.beat_in_bar(end), None, "the bar is not");
        // A Start sent before the ticks come back is not undone by the gap.
        let again = end + Duration::from_secs(5);
        tracker.byte(START, again);
        let end = feed(&mut tracker, again, 128.0, TICKS_PER_BEAT * 5);
        let beat = tracker
            .beat_in_bar(end)
            .ok_or_else(|| anyhow::anyhow!("no place after a new Start"))?;
        assert!((beat - 1.0).abs() < 0.02, "a bar and a beat on: {beat}");
        Ok(())
    }

    /// Ticks at 128 BPM from Start with `change` applied to the time of each,
    /// `None` for one that never arrives; how far the place in the bar is from
    /// the truth at the end, in beats.
    fn astray(ticks: usize, change: impl Fn(usize, f32) -> Option<f32>) -> Result<f32> {
        const GAP: f32 = 60.0 / 128.0 / TICKS_PER_BEAT as f32;
        let mut tracker = ClockTracker::default();
        let start = Instant::now();
        tracker.byte(START, start);
        let mut end = start;
        for tick in 0..ticks {
            if let Some(at) = change(tick, tick as f32 * GAP) {
                end = start + Duration::from_secs_f32(at);
                tracker.byte(CLOCK, end);
            }
        }
        let beat = tracker
            .beat_in_bar(end)
            .ok_or_else(|| anyhow::anyhow!("no place in the bar"))?;
        let truth = (ticks - 1) as f32 / TICKS_PER_BEAT as f32;
        Ok((beat - truth + 2.0).rem_euclid(4.0) - 2.0)
    }

    #[test]
    fn ticks_lost_on_the_way_are_made_up_and_late_ones_are_not_counted_twice() -> Result<()> {
        for lost in [1, 3, 8] {
            let off = astray(400, |tick, at| {
                (!(200..200 + lost).contains(&tick)).then_some(at)
            })?;
            assert!(off.abs() < 0.02, "{lost} lost, {off} beats out");
            // The same number held back and handed over together.
            let off = astray(400, |tick, at| {
                Some(if (200..200 + lost).contains(&tick) {
                    (200 + lost) as f32 * 60.0 / 128.0 / TICKS_PER_BEAT as f32
                } else {
                    at
                })
            })?;
            assert!(off.abs() < 0.02, "{lost} late, {off} beats out");
        }
        // Half the tempo from tick 200 on: every gap is long and none is a
        // loss.
        let off = astray(400, |tick, at| {
            let turn = 200.0 * 60.0 / 128.0 / TICKS_PER_BEAT as f32;
            Some(if tick > 200 { 2.0 * at - turn } else { at })
        })?;
        assert!(off.abs() < 0.02, "a slower clock, {off} beats out");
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

// ============================================================================
// Module:       strobe_audio::clockgrid
// Description:  The beat grid the playlist clock counts bars on: its phase
//               is where onset energy gathers over the last few bars, not
//               where the first or the latest bass hit fell.
//
// Dependencies: std only
// ============================================================================

//! The clock's grid (backlog P-24, D1128).
//!
//! The grid the scenes read (`tempo::BeatGrid`: `syn_BPMTri`, `syn_BPMSin`,
//! `syn_BPMTwitcher`) is aligned by the bass hits the beat picker found: it
//! locks to the first one, then leans toward each. For a kick on every beat
//! that is the beat. For hip hop or drum and bass, whose kicks fall on the
//! "and" as often as on the beat, the first kick may be an off-beat one and
//! the grid then sits half a beat away, and a bar line counted on it is
//! half a beat out. Scenes' pulses are tuned by ear to that grid and must
//! not move, so the clock gets its own.
//!
//! The clock's grid advances at the published tempo, like the other, and its
//! phase is learned: every analysis hop adds its onset strength (the bands'
//! hits of the bass, mid and mid-high bands, weighted in that order; the
//! highs not at all, since hats sit off the beat as often as on it) to the
//! bin of the beat phase it fell at, with a memory of a few bars. The phase
//! with the most energy is the beat, and the grid is slid so that phase is a
//! whole beat. A different phase takes over only when it leads the one in
//! use by [`SWITCH_LEAD`], so two near-equal peaks (an off-beat kick and the
//! beat itself) do not trade places.
//!
//! The published position never runs backwards, whatever corrects it: a
//! correction ahead is taken at once when the grid has just started or has
//! been given up on (a reset), and otherwise at most [`SLEW`] of the beats
//! that went by; a correction behind is a slowing, never a step, so no bar
//! line is repeated. Only a tap or an outside clock's phase may move the
//! position back, and they hold it: a tap for [`HOLD_BEATS`], an outside
//! clock's Start or Song Position for as long as that clock is followed,
//! because a person or a machine has said where the beat is. A clock that goes
//! on saying where it is ([`ClockGrid::follow`]) is slid toward, never stepped.
//!
//! Nothing here allocates: the bins are an array.

/// Bins in a beat's phase.
const BINS: usize = 24;

/// The memory of the bins, in beats (four bars).
const MEMORY_BEATS: f64 = 16.0;

/// Onset energy (in whole hits) the bins must hold before the grid moves for
/// the first time: about two beats of a steady kick.
const ACQUIRE_MASS: f32 = 1.0;

/// How much more the new peak must hold than the bin in use, as a share, for
/// the grid to move to it.
const SWITCH_LEAD: f32 = 0.2;

/// The most the grid slides, per beat that goes by.
const SLEW: f64 = 0.4;

/// How far ahead of the learned beat the clock reads the grid, in seconds.
/// The grid's whole beats sit where the energy gathers, which is where the
/// onsets were detected, a few frames after they sounded; reading the
/// position this far on puts the median whole beat on the kick, within 25 ms
/// on every corpus case (D1129). It is applied to the published position
/// only: the downbeat estimate keeps to the learned one.
const LEAD_SECONDS: f64 = 0.01;

/// How far, in beats, the grid may be from an outside clock before it is
/// moved: under the jitter of a clock read once a frame.
const FOLLOW_SLACK: f64 = 0.02;

/// Beats a tap is kept for.
const HOLD_BEATS: f64 = 32.0;

/// The clock's beat grid.
#[derive(Clone, Debug)]
pub(crate) struct ClockGrid {
    /// Beats at the published tempo, from zero. Never corrected.
    raw: f64,
    /// Added to `raw`: where the learned phase puts the whole beats.
    offset: f64,
    /// Onset energy by the beat phase of `raw` it fell at.
    bins: [f32; BINS],
    /// Whether the grid has taken a phase yet.
    acquired: bool,
    /// The bin the grid is on, once it is.
    peak: usize,
    /// Beats left of a hold.
    hold: f64,
    /// Whether an outside clock sets the tempo.
    outside: bool,
    /// Whether that clock has said where the beat is.
    phased: bool,
    /// How far that clock is ahead of the grid, when it last said, until the
    /// grid has taken it up.
    owed: f64,
    /// How far ahead of the learned beat the published position runs, in
    /// beats: [`LEAD_SECONDS`] at the tempo, never reduced (the position
    /// does not run back).
    lead: f64,
}

impl Default for ClockGrid {
    fn default() -> Self {
        Self {
            raw: 0.0,
            offset: 0.0,
            bins: [0.0; BINS],
            acquired: false,
            peak: 0,
            hold: 0.0,
            outside: false,
            phased: false,
            owed: 0.0,
            lead: 0.0,
        }
    }
}

impl ClockGrid {
    /// The grid's learned position in beats.
    pub(crate) fn beats(&self) -> f64 {
        self.raw + self.offset
    }

    /// The position the clock reads: the learned one a little ahead.
    pub(crate) fn published(&self) -> f64 {
        self.beats() + self.lead
    }

    /// Forgets the learned energy; the next to gather corrects the phase
    /// (ahead at once, never back). A tap's hold and the position stay.
    pub(crate) fn reset(&mut self) {
        self.bins = [0.0; BINS];
        self.acquired = false;
    }

    /// Whether an outside clock sets the tempo. When it stops, what it said
    /// about the phase stops being kept.
    pub(crate) fn set_outside(&mut self, outside: bool) {
        self.outside = outside;
        if !outside {
            self.phased = false;
            self.owed = 0.0;
        }
    }

    /// Whether an outside clock has said where its bar is and is still heard,
    /// so that a bar starts on every fourth beat of the grid.
    pub(crate) fn bar_is_told(&self) -> bool {
        self.phased && self.held()
    }

    /// Where in the bar the outside clock is now. The tempo it is followed at
    /// is its last two beats', smoothed, so a held grid would otherwise keep
    /// whatever a change of tempo, or the beats before the first reading,
    /// left it behind by (D1155).
    pub(crate) fn follow(&mut self, beat_in_bar: f64) {
        if !self.outside || !beat_in_bar.is_finite() {
            return;
        }
        self.phased = true;
        let error = (beat_in_bar - self.beats() + 2.0).rem_euclid(4.0) - 2.0;
        self.owed = if error.abs() > FOLLOW_SLACK {
            error
        } else {
            0.0
        };
    }

    /// Whether a tap or an outside clock holds the phase.
    fn held(&self) -> bool {
        self.hold > 0.0 || (self.outside && self.phased)
    }

    /// One analysis hop: `onset` strength heard `ahead` beats after the
    /// frame began, with `hop_beats` going by per hop at the tempo and the
    /// detection latency worth `latency_beats` of it.
    pub(crate) fn hear(&mut self, onset: f32, ahead: f64, hop_beats: f64, latency_beats: f64) {
        let keep = (-hop_beats / MEMORY_BEATS).exp() as f32;
        for bin in &mut self.bins {
            *bin *= keep;
        }
        if onset > 0.0 && onset.is_finite() {
            let phase = (self.raw + ahead - latency_beats).rem_euclid(1.0);
            let at = ((phase * BINS as f64) as usize).min(BINS - 1);
            if let Some(bin) = self.bins.get_mut(at) {
                *bin += onset;
            }
        }
    }

    /// Runs the grid for `dt` seconds at `bpm`, and slides it toward the
    /// phase the bins show.
    pub(crate) fn advance(&mut self, dt: f32, bpm: f32) {
        let beats = f64::from(dt.max(0.0)) * f64::from(bpm) / 60.0;
        self.raw += beats;
        if dt > 0.0 {
            self.lead = self.lead.max(LEAD_SECONDS * f64::from(bpm) / 60.0);
        }
        self.hold = (self.hold - beats).max(0.0);
        if self.held() {
            // Toward the outside clock at up to twice the speed or down to a
            // tenth of it: never back.
            let step = self.owed.clamp(-0.9 * beats, beats);
            self.offset += step;
            self.owed -= step;
            return;
        }
        let mass: f32 = self.bins.iter().sum();
        if mass < ACQUIRE_MASS {
            // A break has emptied the bins: what comes back sets the phase
            // afresh rather than being slewed toward.
            if mass < ACQUIRE_MASS * 0.25 {
                self.acquired = false;
            }
            return;
        }
        let Some(best) = self.best() else {
            return;
        };
        let first = !self.acquired;
        if first {
            self.acquired = true;
            self.peak = best;
        } else if best != self.peak
            && self.smoothed(best) > (1.0 + SWITCH_LEAD) * self.smoothed(self.peak)
        {
            self.peak = best;
        }
        // The real onsets fall at `raw` phase `centre`: make that whole.
        // Of the offsets that do, the one nearest the one in use.
        let wanted = -self.centre(self.peak);
        let step = (wanted - self.offset + 0.5).rem_euclid(1.0) - 0.5;
        // Never net backwards: a correction behind slows the grid, at most
        // to a tenth of its speed.
        let (ahead, behind) = if first {
            (f64::MAX, 0.9 * beats)
        } else {
            (SLEW * beats, SLEW * beats)
        };
        self.offset += step.clamp(-behind, ahead);
    }

    /// Aligns exactly to a tap: this instant is a whole beat. Held.
    pub(crate) fn on_tap(&mut self) {
        self.offset += (self.raw + self.offset).round() - (self.raw + self.offset);
        self.hold = HOLD_BEATS;
    }

    /// Puts the grid at `beat_in_bar` of the bar nearest to where it is, as
    /// an outside clock's Start or Song Position. Held.
    pub(crate) fn set_phase(&mut self, beat_in_bar: f64) {
        if !beat_in_bar.is_finite() {
            return;
        }
        let phase = beat_in_bar.rem_euclid(4.0);
        let now = self.beats();
        self.offset += ((now - phase) / 4.0).round() * 4.0 + phase - now;
        self.hold = HOLD_BEATS;
        self.phased = true;
        self.owed = 0.0;
    }

    /// The bin with the most energy, its neighbours counted.
    fn best(&self) -> Option<usize> {
        (0..BINS)
            .map(|bin| (bin, self.smoothed(bin)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(bin, _)| bin)
    }

    /// A bin's energy with its two neighbours' (a beat's phase is a circle).
    fn smoothed(&self, bin: usize) -> f32 {
        let at = |i: usize| self.bins.get(i % BINS).copied().unwrap_or(0.0);
        at(bin + BINS - 1) + 2.0 * at(bin) + at(bin + 1)
    }

    /// The phase, in beats, at the centre of the energy around `bin`: the
    /// bin's own centre moved toward the heavier neighbour.
    fn centre(&self, bin: usize) -> f64 {
        let at = |i: usize| f64::from(self.bins.get(i % BINS).copied().unwrap_or(0.0));
        let (before, here, after) = (at(bin + BINS - 1), at(bin), at(bin + 1));
        let total = before + here + after;
        let shift = if total > 0.0 {
            (after - before) / total
        } else {
            0.0
        };
        (bin as f64 + 0.5 + shift) / BINS as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, ensure};

    const DT: f32 = 512.0 / 48_000.0;

    /// Runs `seconds` of a kick at `bpm` whose beats fall `shift` beats after
    /// the grid's zero, returning the grid and the furthest it stepped back.
    fn run(grid: &mut ClockGrid, bpm: f32, shift: f64, seconds: f32) -> f64 {
        let hop_beats = f64::from(DT * bpm / 60.0);
        let latency = f64::from(0.03 * bpm / 60.0);
        let mut back = 0.0_f64;
        let mut hops = 0.0_f32;
        let mut before = grid.beats();
        while hops < seconds {
            // A kick whose beat falls inside this hop.
            let at = grid.raw - shift;
            let onset = if (at + hop_beats).floor() > at.floor() {
                1.0
            } else {
                0.0
            };
            grid.hear(onset, 0.0, hop_beats, latency);
            grid.advance(DT, bpm);
            back = back.max(before - grid.beats());
            before = grid.beats();
            hops += DT;
        }
        back
    }

    #[test]
    fn the_grid_settles_on_the_beat_of_a_steady_kick() -> Result<()> {
        let mut grid = ClockGrid::default();
        run(&mut grid, 120.0, 0.37, 12.0);
        // The next kick falls where the raw clock is 0.37 past a whole beat;
        // the grid has a whole beat there.
        let ahead = (0.37 - grid.raw).rem_euclid(1.0);
        let phase = (grid.beats() + ahead).rem_euclid(1.0);
        let off = phase.min(1.0 - phase);
        ensure!(off < 0.12, "the grid is {off} beats from the kick");
        Ok(())
    }

    #[test]
    fn a_new_phase_is_followed_without_running_backwards() -> Result<()> {
        let mut grid = ClockGrid::default();
        run(&mut grid, 120.0, 0.1, 12.0);
        let back = run(&mut grid, 120.0, 0.6, 20.0);
        ensure!(back < 1e-9, "the grid stepped back {back} beats");
        Ok(())
    }

    #[test]
    fn a_tap_holds_the_phase_it_set() -> Result<()> {
        let mut grid = ClockGrid::default();
        run(&mut grid, 120.0, 0.1, 6.0);
        grid.on_tap();
        let at = grid.beats();
        ensure!((at - at.round()).abs() < 1e-9, "a tap leaves {at}");
        let offset = grid.offset;
        run(&mut grid, 120.0, 0.6, 2.0);
        ensure!(
            (grid.offset - offset).abs() < 1e-9,
            "the held grid slid from {offset} to {}",
            grid.offset
        );
        Ok(())
    }

    #[test]
    fn an_outside_clocks_phase_is_kept_as_long_as_it_is_followed() -> Result<()> {
        let mut grid = ClockGrid::default();
        grid.set_outside(true);
        grid.set_phase(0.0);
        let offset = grid.offset;
        // Far past the tap hold, with a kick on another phase all along.
        let back = run(&mut grid, 120.0, 0.6, 60.0);
        ensure!(
            (grid.offset - offset).abs() < 1e-9,
            "the outside clock's phase slid from {offset} to {}",
            grid.offset
        );
        ensure!(back < 1e-9, "stepped back {back}");
        // When it stops, the learned phase takes over, forward only.
        grid.set_outside(false);
        let back = run(&mut grid, 120.0, 0.6, 20.0);
        ensure!(back < 1e-9, "stepped back {back} after the clock stopped");
        ensure!(
            (grid.offset - offset).abs() > 0.05,
            "the grid never moved to the music"
        );
        Ok(())
    }

    #[test]
    fn an_outside_clock_that_says_where_it_is_is_slid_onto_and_never_back() -> Result<()> {
        // Start at 140 BPM is known; the tempo is only after two beats, and
        // until then the grid ran at 120: a third of a beat short, for good.
        for off in [0.33, -0.33, 1.6, -1.6] {
            let mut grid = ClockGrid::default();
            grid.set_phase(0.0);
            grid.set_outside(true);
            let mut clock = off;
            let mut back = 0.0_f64;
            for _ in 0..(8.0 / DT) as usize {
                let before = grid.beats();
                clock += f64::from(DT) * 140.0 / 60.0;
                grid.follow(clock.rem_euclid(4.0));
                grid.advance(DT, 140.0);
                back = back.max(before - grid.beats());
            }
            let left = (clock - grid.beats() + 2.0).rem_euclid(4.0) - 2.0;
            ensure!(left.abs() < 0.05, "{off} out at Start, {left} after 8 s");
            ensure!(back < 1e-9, "stepped back {back}");
        }
        // Nobody's clock is followed when none sets the tempo.
        let mut free = ClockGrid::default();
        free.follow(1.0);
        ensure!(!free.bar_is_told(), "no outside clock, no told bar");
        Ok(())
    }

    #[test]
    fn a_tap_made_in_silence_survives_the_reset() -> Result<()> {
        let mut grid = ClockGrid::default();
        run(&mut grid, 120.0, 0.1, 6.0);
        grid.on_tap();
        let offset = grid.offset;
        // Silence calls reset every frame.
        for _ in 0..100 {
            grid.reset();
        }
        ensure!(
            (grid.offset - offset).abs() < 1e-12,
            "the reset moved the tap"
        );
        let back = run(&mut grid, 120.0, 0.6, 1.0);
        ensure!(back < 1e-9, "stepped back {back}");
        ensure!(
            (grid.offset - offset).abs() < 1e-9,
            "the tap's hold was lost: {offset} became {}",
            grid.offset
        );
        Ok(())
    }

    #[test]
    fn a_reset_never_runs_the_position_back() -> Result<()> {
        let mut grid = ClockGrid::default();
        run(&mut grid, 120.0, 0.1, 12.0);
        grid.reset();
        let back = run(&mut grid, 120.0, 0.7, 12.0);
        ensure!(back < 1e-9, "stepped back {back} after a reset");
        Ok(())
    }

    #[test]
    fn silence_and_garbage_leave_it_alone() -> Result<()> {
        let mut grid = ClockGrid::default();
        grid.hear(f32::NAN, 0.0, 0.01, 0.0);
        grid.hear(f32::INFINITY, 0.0, 0.01, 0.0);
        grid.advance(DT, 120.0);
        ensure!(grid.beats().is_finite(), "the grid went non-finite");
        grid.set_phase(f64::NAN);
        ensure!(grid.beats().is_finite(), "a NaN phase got in");
        Ok(())
    }
}

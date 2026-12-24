// ============================================================================
// Module:       strobe_audio::downbeat
// Description:  Which beat of the grid starts a bar: per-beat accent and
//               spectral change folded into four slots, with a confidence
//               and hysteresis, and no answer at all when unsure.
//
// Dependencies: std only
// ============================================================================

//! The downbeat estimate (backlog P-02, D233).
//!
//! The beat grid (`tempo::BeatGrid`) knows where beats fall but not which
//! of them is "one", so a bar used to be counted from wherever the grid
//! began (D75). This module listens to each beat of the grid and gives
//! every beat a score from two cues that tend to mark the start of a bar
//! in four-on-the-floor and most popular music:
//!
//! - **accent:** how far the low-end energy *rose* from the previous beat
//!   to this one, in log terms, past [`ACCENT_DEAD_ZONE`]: the energy is
//!   the mean over the beat (the half beat either side of it), so a harder
//!   kick or a sub note starting on "one" counts. It is the rise, not the
//!   level (D1124): a bass note held for a beat or two leaves the beats
//!   after it as loud as "one", and scoring the level credited them all,
//!   which a clap on two and four then outweighed. And it is not the peak,
//!   nor a narrow window around the beat: a kick's peak depends on where
//!   the analysis hops fall against it, and the grid wobbles by a fraction
//!   of a beat, so both vary from beat to beat and read as accents on even
//!   kicks. The mean over the beat moves with neither, and the dead zone
//!   ignores what wobble is left;
//! - **change:** how far the beat's band profile (the mean level of each
//!   band over the beat) *rose* from the previous beat's, in log terms, so
//!   a chord or bass-note change counts however loud it is. Only rises
//!   count, as in spectral flux: an accented beat is followed by a fall,
//!   and counting falls would credit the beat after the downbeat equally.
//!   A band's rise counts only past [`CHANGE_DEAD_ZONE`], and the change's
//!   running mean is floored at [`CHANGE_FLOOR`]: on steady music the
//!   true change is nearly zero, and dividing the wobble of where beat
//!   spans fall by a mean of nearly zero made it the loudest thing heard.
//!
//! Each is divided by its own running mean (floored: [`ACCENT_FLOOR`],
//! [`CHANGE_FLOOR`]), and the accent counts [`ACCENT_WEIGHT`] times, since
//! backbeat claps and snares raise the change cue on two and four of
//! every bar; their sum is added to the slot
//! `beat index mod 4`. Slots decay once a bar with a time constant of
//! [`TAU_BEATS`], so the estimate follows a track change within a few
//! bars, and the slots are compared only when all four have had the same
//! bar: decaying per beat, or comparing mid-bar, favours whichever slot
//! was scored last, enough to call a one-and-three tie for one of them.
//!
//! **Sections outvote both (D1233).** Within a bar the loudest beat need not
//! be "one": on a real track the bass picks up on four, and the two cues said
//! four with full confidence for minutes. But music changes at bar lines: a drop,
//! a new part, a hat coming in. So the four beats after each beat are compared with the four
//! before it. Those are whole bars, in which everything a bar repeats cancels, and what is left
//! is what the music added. A peak of that over [`SECTION_RISE`] is a vote
//! for its slot, as strong as the change, remembered for [`SECTION_TAU_BEATS`]. Only
//! what comes in counts, since what goes out rings on past the bar line. Once
//! one slot has [`SECTION_VOTES`] and leads the next by half, it is the
//! downbeat whatever the beats say.
//!
//! **Confidence is the lead.** The slot with the most evidence is the
//! downbeat; confidence is how far it leads the runner-up, past
//! [`NOISE_LEAD`] and as a fraction of [`FULL_LEAD`], and it is held at zero until [`WARMUP_BEATS`] have
//! taught the means and [`MIN_BEATS`] more have been scored. A kick on every beat or on one and three ties two or four
//! slots and gives a confidence near zero, which is the honest answer: the
//! caller then counts bars as before. Nothing here is a time signature;
//! bars are four beats, as everywhere else (D75).
//!
//! It is zero, too, when the change cue is for another slot than the one that
//! leads ([`CHANGE_AGREES`], D1155). A rock beat has two kicks on three and one on
//! one: the low end says three, the chord says one, and with the accent counting
//! three times the lead was full confidence in the wrong bar.
//!
//! **Hysteresis.** Once reported, the downbeat moves only when another
//! slot has led for [`SWITCH_BARS`] bars in a row, so one loud fill
//! cannot shift every bar line. [`Downbeat::reset`] forgets everything; the
//! analyser calls it when the grid loses its lock, since the grid's beat
//! numbers no longer mean the same beats after it re-aligns.

/// Beats in a bar.
pub const BEATS_PER_BAR: usize = 4;

/// Bins in the profile: log-spaced groups of FFT bins from about 45 Hz to
/// 3 kHz, lowest first (D1129). Four band levels cannot see a bass note move
/// from one pitch to the next inside the bass band.
pub const BANDS: usize = 16;

/// Time constant of the slots' memory, in beats (eight bars).
pub const TAU_BEATS: f32 = 32.0;

/// Beats that only teach the features' means, before any slot is scored:
/// a score against a mean of one or two beats is noise.
pub const WARMUP_BEATS: u32 = 8;

/// Beats scored before any estimate (four bars), after the warm-up.
pub const MIN_BEATS: u32 = 16;

/// The lead over the runner-up, as a fraction of the leader, that counts
/// as full confidence.
pub const FULL_LEAD: f32 = 0.4;

/// A lead this small is noise, not a downbeat: even kicks at a tempo whose
/// beat does not divide the analysis hop wobble by up to about 7 %, and a
/// heavy reverb or a clap on the backbeat can lead by twice that for a
/// bar or two (D1124).
pub const NOISE_LEAD: f32 = 0.2;

/// Bars a challenger must lead in a row before the downbeat moves.
pub const SWITCH_BARS: u32 = 2;

/// Time constant of the features' running means, in beats.
const MEAN_TAU_BEATS: f32 = 16.0;

/// A band's log rise from one beat to the next that is still noise
/// (about 22 %): beat spans differ by a hop and catch more or less of a
/// kick's tail.
pub const CHANGE_DEAD_ZONE: f32 = 0.2;

/// The least the change's running mean is taken to be, so a steady track's
/// near-zero change is not inflated into a cue.
pub const CHANGE_FLOOR: f32 = 0.3;

/// How many times the change cue the low-end accent's rise counts.
pub const ACCENT_WEIGHT: f32 = 3.0;

/// A rise in the low-end accent from one beat to the next, in log terms,
/// that is still noise (the same share as [`CHANGE_DEAD_ZONE`]).
pub const ACCENT_DEAD_ZONE: f32 = 0.2;

/// The least the accent rise's running mean is taken to be (the change
/// cue's reasoning, for the accent).
pub const ACCENT_FLOOR: f32 = 0.1;

/// The share of the change cue's strongest slot the reported one must have for
/// the two cues to be of one mind (D1155). On every corpus track with a bar to
/// find it is the strongest itself; 0.8 and 0.95 give the same answers there.
pub const CHANGE_AGREES: f32 = 0.9;

/// The mean log rise over the bands from one bar to the next that is a section
/// starting (about half as loud again). A loop of four chords under a reverb
/// rises by up to 0.33 on beats of its own; a real track's sections by 0.4
/// to 1.2.
pub const SECTION_RISE: f32 = 0.4;

/// How many times the track's usual rise from bar to bar a section's is. A
/// chord on every bar rises as much each time, and says nothing here that
/// the change cue does not say better.
pub const SECTION_OVER_USUAL: f32 = 2.5;

/// Beats of rises heard before one can vote (four bars): until then nothing
/// is usual, and a grid that has just found the beat is still moving.
const SECTION_WARMUP: u32 = 24;

/// Time constant of the usual rise, in beats.
const USUAL_TAU_BEATS: f32 = 32.0;

/// The votes that are enough: a drop alone, or a few smaller changes.
pub const SECTION_VOTES: f32 = 0.6;

/// Time constant of the votes, in beats (64 bars): sections are that far
/// apart.
pub const SECTION_TAU_BEATS: f32 = 256.0;

/// The most one section can vote.
const SECTION_MOST: f32 = 1.0;

/// A band under this share of the loudest is silence to the comparison, so
/// a trace of hiss that doubles is no section.
const SECTION_FLOOR: f32 = 0.02;

/// Beats a rise must be the largest for, either side.
const SECTION_REACH: usize = 3;

/// Keeps logs and divisions finite in silence.
const FLOOR: f32 = 1e-4;

/// A downbeat estimate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    /// The grid beat, modulo four, that starts a bar: bar `n` starts at
    /// grid beat `4n + offset`.
    pub offset: u8,
    /// 0 to 1: how far that beat leads the next best.
    pub confidence: f32,
}

/// The estimator. Feed it once per analysis step with [`Downbeat::observe`].
#[derive(Clone, Debug, Default)]
pub struct Downbeat {
    /// The grid beat being collected (nearest whole beat).
    current: Option<i64>,
    /// The accent summed over the current beat.
    accent: f32,
    /// Band levels summed over the current beat, and how many steps.
    sum: [f32; BANDS],
    steps: u32,
    /// The previous beat's band profile.
    previous: Option<[f32; BANDS]>,
    /// The previous beat's accent.
    previous_accent: Option<f32>,
    /// Running means of the two features.
    accent_mean: f32,
    change_mean: f32,
    /// Evidence per slot.
    slots: [f32; BEATS_PER_BAR],
    /// The part of it that is the change cue's.
    changes: [f32; BEATS_PER_BAR],
    /// Whole beats heard since the last reset.
    seen: u32,
    /// The reported downbeat slot, and its confidence when last compared.
    reported: Option<u8>,
    confidence: f32,
    /// The last two bars' band profiles, by beat modulo eight.
    bars: [[f32; BANDS]; 2 * BEATS_PER_BAR],
    /// The rises at the last beats, newest last.
    rises: [f32; 2 * SECTION_REACH + 1],
    /// The usual rise, up to the last beat of `rises`' first half.
    usual: f32,
    /// Whole beats in a row that `bars` holds.
    kept: u32,
    /// Votes per slot of the sections that began there.
    sections: [f32; BEATS_PER_BAR],
    /// A slot leading the reported one, and for how many bars.
    challenger: Option<(u8, u32)>,
}

impl Downbeat {
    /// A fresh estimator.
    pub fn new() -> Self {
        Self::default()
    }

    /// One analysis step: the grid position in beats, the low-end accent
    /// energy heard in this step, and the four band levels.
    pub fn observe(&mut self, beats: f64, accent: f32, bands: [f32; BANDS]) {
        if !beats.is_finite() || !accent.is_finite() || bands.iter().any(|b| !b.is_finite()) {
            return;
        }
        let nearest = beats.round();
        let index = nearest as i64;
        match self.current {
            Some(current) if current == index => {}
            Some(current) => {
                if index == current + 1 {
                    self.close(current);
                } else {
                    // The grid jumped (a snap, or a long stall): the beat
                    // being collected is not a whole beat; drop it.
                    self.previous = None;
                    self.previous_accent = None;
                    self.kept = 0;
                    self.rises = Default::default();
                }
                self.start(index);
            }
            None => self.start(index),
        }
        self.accent += accent.max(0.0);
        for (sum, band) in self.sum.iter_mut().zip(bands) {
            *sum += band.max(0.0);
        }
        self.steps += 1;
    }

    /// The downbeat, once there is one.
    pub fn estimate(&self) -> Option<Bar> {
        let offset = self.reported?;
        Some(Bar {
            offset,
            confidence: self.confidence,
        })
    }

    /// Forgets everything (the grid lost its lock).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn start(&mut self, index: i64) {
        self.current = Some(index);
        self.accent = 0.0;
        self.sum = [0.0; BANDS];
        self.steps = 0;
    }

    /// Scores the finished beat `index` and updates the estimate.
    fn close(&mut self, index: i64) {
        if self.steps == 0 {
            return;
        }
        let steps = self.steps as f32;
        let accent = self.accent / steps;
        let profile = self.sum.map(|sum| sum / steps);
        let change = self.previous.map_or(0.0, |previous| {
            previous
                .iter()
                .zip(profile)
                .map(|(before, now)| {
                    (((now + FLOOR) / (before + FLOOR)).ln() - CHANGE_DEAD_ZONE).max(0.0)
                })
                .sum::<f32>()
        });
        self.previous = Some(profile);
        self.vote(index, profile);
        let rise = self.previous_accent.map_or(0.0, |before| {
            (((accent + FLOOR) / (before + FLOOR)).ln() - ACCENT_DEAD_ZONE).max(0.0)
        });
        self.previous_accent = Some(accent);

        // A plain average while warming up, then a running one.
        let blend = if self.seen < WARMUP_BEATS {
            1.0 / (self.seen as f32 + 1.0)
        } else {
            1.0 - (-1.0 / MEAN_TAU_BEATS).exp()
        };
        self.accent_mean += (rise - self.accent_mean) * blend;
        self.change_mean += (change - self.change_mean) * blend;
        self.seen = self.seen.saturating_add(1);
        if self.seen <= WARMUP_BEATS {
            return;
        }
        let changed = change / self.change_mean.max(CHANGE_FLOOR);
        let score = ACCENT_WEIGHT * rise / self.accent_mean.max(ACCENT_FLOOR) + changed;

        let slot = index.rem_euclid(BEATS_PER_BAR as i64) as usize;
        if slot == 0 {
            let keep = (-(BEATS_PER_BAR as f32) / TAU_BEATS).exp();
            for evidence in self.slots.iter_mut().chain(&mut self.changes) {
                *evidence *= keep;
            }
        }
        if let Some(evidence) = self.slots.get_mut(slot) {
            *evidence += score;
        }
        if let Some(evidence) = self.changes.get_mut(slot) {
            *evidence += changed;
        }
        if slot == BEATS_PER_BAR - 1 {
            self.decide();
        }
    }

    /// Hears whether a section began a bar ago, and gives its slot the
    /// vote.
    fn vote(&mut self, index: i64, profile: [f32; BANDS]) {
        const SPAN: i64 = 2 * BEATS_PER_BAR as i64;
        const BAR: i64 = BEATS_PER_BAR as i64;
        for votes in &mut self.sections {
            *votes *= (-1.0 / SECTION_TAU_BEATS).exp();
        }
        if let Some(slot) = self.bars.get_mut(index.rem_euclid(SPAN) as usize) {
            *slot = profile;
        }
        self.kept = self.kept.saturating_add(1);
        let rise = if self.kept < 2 * BEATS_PER_BAR as u32 {
            0.0
        } else {
            // The bar that ends with this beat, against the one before it.
            // The logs are averaged and not the levels: a bar with one quiet
            // beat in it is then plainly less than a whole loud bar, and the
            // rise is sharpest on the beat where the section began.
            let loudest = self.bars.iter().flatten().fold(0.0_f32, |a, b| a.max(*b));
            let floor = SECTION_FLOOR * loudest + FLOOR;
            let start = index - BAR + 1;
            let mut change = [0.0_f32; BANDS];
            for beat in start - BAR..=index {
                let sign = if beat < start { -1.0 } else { 1.0 };
                let levels = self.bars.get(beat.rem_euclid(SPAN) as usize);
                for (sum, level) in change.iter_mut().zip(levels.into_iter().flatten()) {
                    *sum += sign * (level + floor).ln();
                }
            }
            let risen: f32 = change.iter().map(|sum| (sum / BAR as f32).max(0.0)).sum();
            risen / BANDS as f32
        };
        self.rises.rotate_left(1);
        if let Some(last) = self.rises.last_mut() {
            *last = rise;
        }
        let middle = self.rises.get(SECTION_REACH).copied().unwrap_or(0.0);
        let usual = self.usual;
        let oldest = self.rises.first().copied().unwrap_or(0.0);
        self.usual += (oldest - usual) * (1.0 - (-1.0 / USUAL_TAU_BEATS).exp());
        if self.kept < SECTION_WARMUP {
            return;
        }
        let largest = self.rises.iter().all(|other| *other <= middle);
        if middle > SECTION_RISE.max(SECTION_OVER_USUAL * usual) && largest {
            let began = index - BAR + 1 - SECTION_REACH as i64;
            if let Some(votes) = self.sections.get_mut(began.rem_euclid(BAR) as usize) {
                *votes += middle.min(SECTION_MOST);
            }
            self.decide();
        }
    }

    /// The slot the sections have settled on, and how sure they are.
    fn section_leader(&self) -> Option<Bar> {
        let mut ranked = [(0_u8, 0.0_f32); BEATS_PER_BAR];
        for ((slot, votes), entry) in (0_u8..).zip(self.sections).zip(&mut ranked) {
            *entry = (slot, votes);
        }
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        let [(offset, most), (_, next), ..] = ranked;
        (most >= SECTION_VOTES && next <= 0.5 * most).then(|| Bar {
            offset,
            confidence: (1.0 - next / most).clamp(0.0, 1.0),
        })
    }

    /// Moves the reported downbeat, with hysteresis.
    fn decide(&mut self) {
        if let Some(bar) = self.section_leader() {
            self.reported = Some(bar.offset);
            self.confidence = bar.confidence;
            self.challenger = None;
            return;
        }
        if self.seen < WARMUP_BEATS + MIN_BEATS {
            return;
        }
        let Some(best) = self.leader() else {
            return;
        };
        match self.reported {
            None => {
                if self.confidence_of(best) > 0.0 {
                    self.reported = Some(best);
                }
            }
            Some(reported) if reported == best => self.challenger = None,
            Some(_) => {
                let count = match self.challenger {
                    Some((slot, count)) if slot == best => count + 1,
                    Some(_) | None => 1,
                };
                if count >= SWITCH_BARS {
                    self.reported = Some(best);
                    self.challenger = None;
                } else {
                    self.challenger = Some((best, count));
                }
            }
        }
        self.confidence = self.reported.map_or(0.0, |slot| self.confidence_of(slot));
    }

    /// The slot with the most evidence.
    fn leader(&self) -> Option<u8> {
        let mut best: Option<(usize, f32)> = None;
        for (slot, &evidence) in self.slots.iter().enumerate() {
            if best.is_none_or(|(_, most)| evidence > most) {
                best = Some((slot, evidence));
            }
        }
        best.and_then(|(slot, _)| u8::try_from(slot).ok())
    }

    /// How far `slot` leads every other slot, 0 to 1; 0 when the change cue
    /// is for another.
    fn confidence_of(&self, slot: u8) -> f32 {
        if self.seen < WARMUP_BEATS + MIN_BEATS {
            return 0.0;
        }
        let slot = usize::from(slot);
        let Some(&own) = self.slots.get(slot) else {
            return 0.0;
        };
        let rival = self
            .slots
            .iter()
            .enumerate()
            .filter(|&(other, _)| other != slot)
            .map(|(_, &evidence)| evidence)
            .fold(0.0_f32, f32::max);
        if own <= FLOOR {
            return 0.0;
        }
        // The accent outweighs the change, so it alone can put a slot far
        // ahead. When the change cue is for another slot the two disagree
        // about the bar, and a lead is not a reason to be sure.
        let most = self.changes.iter().copied().fold(0.0_f32, f32::max);
        if self.changes.get(slot).copied().unwrap_or(0.0) < CHANGE_AGREES * most {
            return 0.0;
        }
        let lead = (own - rival) / own;
        ((lead - NOISE_LEAD) / (FULL_LEAD - NOISE_LEAD)).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steps per beat: about 94 Hz analysis at 120 BPM.
    const STEPS: usize = 47;

    /// Feeds `beats` whole beats starting at grid beat `first`, with
    /// `accent(beat)` for the quarter beat after the beat and `bands(beat)`
    /// held over it.
    fn feed(
        downbeat: &mut Downbeat,
        first: i64,
        beats: i64,
        accent: impl Fn(i64) -> f32,
        bands: impl Fn(i64) -> [f32; BANDS],
    ) {
        for beat in first..first + beats {
            for step in 0..STEPS {
                // Steps from half a beat before the beat to half after, as
                // the nearest-beat rule collects them.
                let position = beat as f64 - 0.5 + (step as f64 + 0.5) / STEPS as f64;
                // A kick's energy lasts about a quarter of a beat.
                let on = (0.0..0.25).contains(&(position - beat as f64));
                downbeat.observe(position, if on { accent(beat) } else { 0.02 }, bands(beat));
            }
        }
    }

    /// Spreads four levels (bass first) over the profile's bins.
    fn wide(four: [f32; 4]) -> [f32; BANDS] {
        std::array::from_fn(|bin| four.get(bin * 4 / BANDS).copied().unwrap_or(0.0))
    }

    fn flat(_: i64) -> [f32; BANDS] {
        wide([0.5, 0.4, 0.3, 0.2])
    }

    #[test]
    fn a_heavier_hit_on_one_is_found_at_any_grid_offset() {
        for offset in 0..4_i64 {
            let mut downbeat = Downbeat::new();
            // The bar starts on grid beats 4n + offset.
            let accent = |beat: i64| {
                if (beat - offset).rem_euclid(4) == 0 {
                    1.0
                } else {
                    0.6
                }
            };
            feed(&mut downbeat, 3, 64, accent, flat);
            let bar = downbeat.estimate();
            assert_eq!(
                bar.map(|bar| bar.offset),
                Some(offset as u8),
                "offset {offset}: {bar:?}"
            );
            assert!(
                bar.is_some_and(|bar| bar.confidence > 0.5),
                "and sure of it: {bar:?}"
            );
        }
    }

    #[test]
    fn a_change_of_chord_each_bar_marks_the_downbeat_without_any_accent() {
        let mut downbeat = Downbeat::new();
        // Even kicks; the harmony moves every four beats starting at beat 2.
        let bands = |beat: i64| {
            if (beat - 2).div_euclid(4) % 2 == 0 {
                wide([0.5, 0.6, 0.2, 0.2])
            } else {
                wide([0.5, 0.2, 0.6, 0.2])
            }
        };
        feed(&mut downbeat, 0, 64, |_| 0.8, bands);
        assert_eq!(
            downbeat.estimate().map(|bar| bar.offset),
            Some(2),
            "{:?}",
            downbeat.estimate()
        );
    }

    #[test]
    fn even_kicks_give_no_confident_downbeat() {
        let mut downbeat = Downbeat::new();
        feed(&mut downbeat, 0, 64, |_| 0.8, flat);
        assert!(
            downbeat.estimate().is_none_or(|bar| bar.confidence < 0.1),
            "nothing to tell the beats apart: {:?}",
            downbeat.estimate()
        );
        let mut one_and_three = Downbeat::new();
        feed(
            &mut one_and_three,
            0,
            64,
            |beat| if beat % 2 == 0 { 1.0 } else { 0.4 },
            flat,
        );
        assert!(
            one_and_three
                .estimate()
                .is_none_or(|bar| bar.confidence < 0.1),
            "one and three tie: {:?}",
            one_and_three.estimate()
        );
    }

    #[test]
    fn nothing_is_said_before_four_bars_and_a_reset_forgets() {
        let mut downbeat = Downbeat::new();
        let accent = |beat: i64| if beat % 4 == 1 { 1.0 } else { 0.5 };
        let early = i64::from(WARMUP_BEATS + MIN_BEATS) - 2;
        feed(&mut downbeat, 0, early, accent, flat);
        assert_eq!(downbeat.estimate(), None, "too early");
        feed(&mut downbeat, early, 16, accent, flat);
        assert_eq!(
            downbeat.estimate().map(|bar| bar.offset),
            Some(1),
            "then found"
        );
        downbeat.reset();
        assert_eq!(downbeat.estimate(), None, "forgotten");
    }

    #[test]
    fn one_loud_fill_does_not_move_the_bar_but_a_new_track_does() {
        let mut downbeat = Downbeat::new();
        let on = |offset: i64| {
            move |beat: i64| {
                if (beat - offset).rem_euclid(4) == 0 {
                    1.0
                } else {
                    0.5
                }
            }
        };
        feed(&mut downbeat, 0, 64, on(0), flat);
        assert_eq!(downbeat.estimate().map(|bar| bar.offset), Some(0), "found");
        // A two-beat fill hammering beat 3.
        feed(
            &mut downbeat,
            64,
            4,
            |beat| if beat % 4 == 3 { 3.0 } else { 0.5 },
            flat,
        );
        feed(&mut downbeat, 68, 4, on(0), flat);
        assert_eq!(
            downbeat.estimate().map(|bar| bar.offset),
            Some(0),
            "a fill is not a new bar line"
        );
        // A new track whose bars start a beat later, for sixteen bars.
        feed(&mut downbeat, 72, 64, on(1), flat);
        assert_eq!(
            downbeat.estimate().map(|bar| bar.offset),
            Some(1),
            "followed: {:?}",
            downbeat.estimate()
        );
    }

    #[test]
    fn a_jump_in_the_grid_and_bad_input_are_survived() {
        let mut downbeat = Downbeat::new();
        let accent = |beat: i64| if beat % 4 == 0 { 1.0 } else { 0.5 };
        feed(&mut downbeat, 0, 32, accent, flat);
        downbeat.observe(f64::NAN, 1.0, flat(0));
        downbeat.observe(40.0, f32::INFINITY, flat(0));
        // A snap of several beats: the partial beat is dropped.
        feed(&mut downbeat, 44, 32, accent, flat);
        assert_eq!(
            downbeat.estimate().map(|bar| bar.offset),
            Some(0),
            "{:?}",
            downbeat.estimate()
        );
    }

    #[test]
    fn sections_that_begin_on_one_outvote_a_pickup_on_four() {
        // The bass picks up on four, which reads as the accent, and every
        // eight bars something joins on one (D1233).
        let mut downbeat = Downbeat::new();
        let accent = |beat: i64| if beat.rem_euclid(4) == 3 { 1.0 } else { 0.6 };
        feed(&mut downbeat, 0, 32, accent, flat);
        assert_eq!(
            downbeat.estimate().map(|bar| bar.offset),
            Some(3),
            "with one section the pickup is all there is"
        );
        let joined = |beat: i64| {
            let more = if beat.rem_euclid(64) >= 32 { 0.4 } else { 0.0 };
            wide([0.5, 0.4, 0.05 + more, 0.02 + more])
        };
        feed(&mut downbeat, 32, 96, accent, joined);
        let bar = downbeat.estimate();
        assert_eq!(bar.map(|bar| bar.offset), Some(0), "the sections: {bar:?}");
        assert!(bar.is_some_and(|bar| bar.confidence > 0.8), "sure: {bar:?}");
    }

    #[test]
    fn a_pattern_that_repeats_every_bar_has_no_sections() {
        let mut downbeat = Downbeat::new();
        let bands = |beat: i64| {
            let loud = if beat.rem_euclid(4) == 1 { 0.9 } else { 0.1 };
            wide([0.5, loud, 0.3, loud])
        };
        feed(&mut downbeat, 0, 128, |_| 0.6, bands);
        assert_eq!(downbeat.sections, [0.0; 4], "nothing joined");
    }
}

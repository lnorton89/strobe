// ============================================================================
// Module:       strobe_app::gpuwatch
// Description:  Notices a GPU that has stopped finishing work without anyone
//               saying so: when to ask the driver, and when to call it a loss
//               whatever the driver answers.
//
// Dependencies: strobe-gfx (ResetStatus)
// ============================================================================

//! A GPU that died and said nothing (D1170).
//!
//! The recovery policy ([`crate::recovery`]) hears of a loss from a call that
//! fails or from the driver's reset status, which was read at the end of a
//! finished frame only. A real reset on an Intel UHD 620 gave neither: the
//! swap that was stuck came back without an error, no timer query ever
//! became ready again, and a hidden output, which sits a frame out while its
//! timers are all waiting, never finished another frame. So nothing asked,
//! and the show was dead with the event loop turning.
//!
//! [`GpuWatch`] is looked at once a turn of the event loop, not once a frame.
//! It judges by what the **GPU finished** first: a paused show, a minimised
//! output, a sleeping display and an ended playlist all leave the GPU with
//! nothing unfinished, and a slow scene finishes a frame every so often, so
//! none of them can look like a loss. Behind that is a plain clock on the
//! show itself, for a reason nobody has thought of yet: something is loaded
//! to play, the output has a size, the loop turns, and no frame is drawn.
//!
//! | Seen | Done |
//! |---|---|
//! | work waiting, none finished for [`ASK_AFTER`] | the results and the reset status are read, once a second |
//! | a turn of the loop longer than [`LONG_TURN`] | the status is read at once, and a small draw is checked to land |
//! | the status says reset, at any of those | a loss, as the driver says |
//! | the small draw does not land | a loss the driver did not report |
//! | nothing finished for [`SILENT_AFTER`] | a loss the driver did not report |
//! | a show is up and no frame was drawn for [`SILENT_AFTER`] | the same |
//! | the same, on a context whose results never came at all | the small draw decides: a loss, or timers that do not work here |
//!
//! Time is counted by turns, [`MOST_PER_TURN`] at most for each: a machine
//! that slept or a compile that held the loop for ten seconds is not ten
//! seconds in which the GPU did nothing.
//!
//! No GL and no clock in it, like `recovery.rs`: the app feeds it.

use std::time::{Duration, Instant};
use strobe_gfx::gl::ResetStatus;

/// Work waiting this long with none finished is worth asking about. A scene
/// at 2.5 frames a second finishes one every 0.4 s.
pub const ASK_AFTER: Duration = Duration::from_secs(1);

/// How often to ask while it goes on: the status is a driver round trip.
const ASK_PERIOD: Duration = Duration::from_secs(1);

/// A turn of the event loop this long may have been a call stuck on a GPU
/// that was being reset (Windows gives it two seconds).
pub const LONG_TURN: Duration = Duration::from_secs(2);

/// With nothing finished for this long the GPU is taken as lost, whatever
/// the driver says. Past Windows' own limit of two seconds plus five for the
/// driver to come back, so that a driver that does report a reset is heard
/// first, and past the five seconds a first cue may be held.
pub const SILENT_AFTER: Duration = Duration::from_secs(8);

/// The most one turn of the loop counts for.
const MOST_PER_TURN: Duration = Duration::from_secs(1);

/// What the app sees at one turn, all of it at hand without a driver call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Look {
    /// Frame results (timer queries, or a fence) the GPU still owes.
    pub waiting: bool,
    /// Frame results read so far on this context.
    pub done: u64,
    /// Prepared scenes whose fence has not signalled (D1116).
    pub fences: usize,
    /// A scene or a started playlist is up and the output is not minimised,
    /// shown or hidden: frames are due, paused or not.
    pub showing: bool,
    /// Output frames drawn so far.
    pub drawn: u64,
}

/// Why the driver should be asked now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Work has waited with none finished.
    Quiet,
    /// The loop was held for this long.
    LongTurn(Duration),
}

/// What asking came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Carry on.
    Fine,
    /// The driver reported a reset.
    Reset(ResetStatus),
    /// The GPU is lost and the driver has not said so. The text says how it
    /// is known.
    Silent(String),
    /// The GPU works and its frame results never come on this context: they
    /// are not to be relied on.
    ResultsUseless,
}

/// How long something has gone on with no change, counted by turns.
#[derive(Debug, Clone, Copy, Default)]
struct Quiet {
    for_: Duration,
    mark: u64,
}

impl Quiet {
    fn turn(&mut self, step: Duration, waiting: bool, mark: u64) {
        if !waiting || mark != self.mark {
            self.for_ = Duration::ZERO;
        } else {
            self.for_ = self.for_.saturating_add(step);
        }
        self.mark = mark;
    }
}

/// The watch's state. Made anew with each context.
#[derive(Debug, Clone, Default)]
pub struct GpuWatch {
    last_turn: Option<Instant>,
    last_ask: Option<Instant>,
    frames: Quiet,
    fences: Quiet,
    drawn: Quiet,
}

impl GpuWatch {
    /// One turn of the event loop. Arithmetic only; an answer means the
    /// caller should read what it can and call [`Self::judge`].
    pub fn turn(&mut self, now: Instant, look: Look) -> Option<Ask> {
        let turn = self
            .last_turn
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        self.last_turn = Some(now);
        let step = turn.min(MOST_PER_TURN);
        self.frames.turn(step, look.waiting, look.done);
        let fences = u64::try_from(look.fences).unwrap_or(u64::MAX);
        self.fences.turn(step, look.fences > 0, fences);
        self.drawn.turn(step, look.showing, look.drawn);
        if turn >= LONG_TURN {
            self.last_ask = Some(now);
            return Some(Ask::LongTurn(turn));
        }
        let quiet = self.frames.for_.max(self.fences.for_).max(self.drawn.for_) >= ASK_AFTER;
        let due = self
            .last_ask
            .is_none_or(|last| now.saturating_duration_since(last) >= ASK_PERIOD);
        if quiet && due {
            self.last_ask = Some(now);
            return Some(Ask::Quiet);
        }
        None
    }

    /// The verdict, once the results that were ready have been taken (`look`
    /// is what is seen after that) and the driver was asked for its `status`.
    /// `lands` draws something small and reads it back, which waits for the
    /// GPU: it is called only where no cheaper answer will do.
    pub fn judge(
        &mut self,
        ask: Ask,
        look: Look,
        status: Option<ResetStatus>,
        lands: impl FnOnce() -> bool,
    ) -> Verdict {
        if let Some(status) = status.filter(|status| status.is_reset()) {
            return Verdict::Reset(status);
        }
        self.frames.turn(Duration::ZERO, look.waiting, look.done);
        if let Ask::LongTurn(held) = ask {
            return if lands() {
                Verdict::Fine
            } else {
                Verdict::Silent(format!(
                    "after a stall of {:.1} s the GPU no longer draws, and the driver has reported \
                     no reset",
                    held.as_secs_f64()
                ))
            };
        }
        if self.frames.for_ < SILENT_AFTER {
            if self.drawn.for_ < SILENT_AFTER {
                return Verdict::Fine;
            }
            return Verdict::Silent(format!(
                "the output has drawn no frame for {} s with a show up, and the driver has \
                 reported no reset",
                self.drawn.for_.as_secs()
            ));
        }
        // Frame results that have come before are to be believed when they
        // stop. Ones that never have may be a driver that never gives any,
        // and a healthy show must not be rebuilt over that.
        if look.done == 0 && lands() {
            self.frames = Quiet::default();
            self.drawn = Quiet::default();
            return Verdict::ResultsUseless;
        }
        Verdict::Silent(format!(
            "the GPU has finished nothing for {} s, and the driver has reported no reset",
            self.frames.for_.as_secs()
        ))
    }

    /// How long frame results have been waited for.
    pub fn quiet_for(&self) -> Duration {
        self.frames.for_
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A driver and the loop around it, a turn at a time.
    struct Rig {
        now: Instant,
        watch: GpuWatch,
        look: Look,
        /// What the driver answers.
        status: Option<ResetStatus>,
        /// Whether a small draw lands.
        lands: bool,
        /// Small draws made.
        draws: u32,
        /// Times the driver was asked.
        asked: u32,
    }

    impl Rig {
        fn playing() -> Self {
            Self {
                now: Instant::now(),
                watch: GpuWatch::default(),
                look: Look {
                    waiting: true,
                    done: 100,
                    ..Look::default()
                },
                status: Some(ResetStatus::NoError),
                lands: true,
                draws: 0,
                asked: 0,
            }
        }

        /// One turn, `ms` after the last.
        fn turn(&mut self, ms: u64) -> Verdict {
            self.now += Duration::from_millis(ms);
            let Some(ask) = self.watch.turn(self.now, self.look) else {
                return Verdict::Fine;
            };
            self.asked += 1;
            let (lands, draws) = (self.lands, &mut self.draws);
            self.watch.judge(ask, self.look, self.status, || {
                *draws += 1;
                lands
            })
        }

        /// Turns of `ms` for `seconds`; the first verdict that is not fine,
        /// and when.
        fn run(&mut self, ms: u64, seconds: u64) -> Option<(f64, Verdict)> {
            let turns = seconds * 1000 / ms;
            for turn in 1..=turns {
                let verdict = self.turn(ms);
                if verdict != Verdict::Fine {
                    return Some(((turn * ms) as f64 / 1000.0, verdict));
                }
            }
            None
        }
    }

    #[test]
    fn a_gpu_that_stops_and_reports_nothing_is_a_loss_in_eight_seconds() {
        let mut rig = Rig::playing();
        rig.turn(16);
        let found = rig.run(16, 60);
        assert!(
            matches!(&found, Some((at, Verdict::Silent(why)))
                if (8.0..10.0).contains(at) && why.contains("finished nothing for 8 s")),
            "the dead show of the T480: {found:?}"
        );
        assert_eq!(rig.draws, 0, "results that used to come need no draw");
        assert!(rig.asked <= 9, "asked once a second: {}", rig.asked);
    }

    #[test]
    fn a_driver_that_cannot_be_asked_at_all_is_a_loss_too() {
        let mut rig = Rig::playing();
        rig.status = None;
        assert!(
            matches!(rig.run(33, 60), Some((_, Verdict::Silent(_)))),
            "a context that is not robust"
        );
    }

    #[test]
    fn a_reset_reported_late_is_taken_with_the_drivers_word() {
        let mut rig = Rig::playing();
        assert_eq!(rig.run(16, 4), None, "four seconds of nothing");
        rig.status = Some(ResetStatus::Guilty);
        let found = rig.run(16, 60);
        assert!(
            matches!(found, Some((at, Verdict::Reset(ResetStatus::Guilty))) if at <= 1.1),
            "read within a second of being reported, before the eight are up: {found:?}"
        );
    }

    #[test]
    fn a_fence_that_never_signals_has_the_status_read_and_is_no_loss_alone() {
        let mut rig = Rig::playing();
        rig.look = Look {
            waiting: false,
            fences: 1,
            ..Look::default()
        };
        assert_eq!(
            rig.run(16, 6),
            None,
            "a first cue held for its fences is not a loss"
        );
        assert!(rig.asked >= 4, "the status was read: {}", rig.asked);
        rig.status = Some(ResetStatus::Unknown);
        assert!(
            matches!(
                rig.run(16, 3),
                Some((_, Verdict::Reset(ResetStatus::Unknown)))
            ),
            "and is believed when it changes"
        );
    }

    #[test]
    fn a_show_that_draws_nothing_is_a_loss_whatever_the_gpu_says() {
        let mut rig = Rig::playing();
        rig.look = Look {
            showing: true,
            drawn: 500,
            ..Look::default()
        };
        let found = rig.run(33, 60);
        assert!(
            matches!(&found, Some((at, Verdict::Silent(why)))
                if (8.0..10.0).contains(at) && why.contains("no frame for 8 s with a show up")),
            "nothing is owed, no call failed, and the show stands still: {found:?}"
        );
        // Minimised, or nothing loaded: no frame is due.
        let mut rig = Rig::playing();
        rig.look = Look {
            drawn: 500,
            ..Look::default()
        };
        assert_eq!(rig.run(33, 3600), None, "an hour with no frame due");
    }

    #[test]
    fn a_paused_or_held_show_draws_on_and_is_no_loss() {
        let mut rig = Rig::playing();
        rig.look = Look {
            showing: true,
            ..Look::default()
        };
        for frame in 0..5000 {
            rig.look.drawn += 1;
            assert_eq!(rig.turn(33), Verdict::Fine, "frame {frame}");
        }
        assert_eq!(rig.asked, 0, "and no driver call is spent on it");
    }

    #[test]
    fn a_long_stall_that_leaves_the_gpu_dead_is_a_loss_at_once() {
        let mut rig = Rig::playing();
        rig.look.waiting = false;
        rig.turn(16);
        rig.lands = false;
        let verdict = rig.turn(5000);
        assert!(
            matches!(&verdict, Verdict::Silent(why) if why.contains("a stall of 5.0 s")),
            "every query answers, no error, no picture: {verdict:?}"
        );
    }

    #[test]
    fn a_long_compile_or_a_machine_that_slept_is_not_a_loss() {
        let mut rig = Rig::playing();
        rig.turn(16);
        for held in [3_000, 25_000, 3_600_000 * 8] {
            assert_eq!(rig.turn(held), Verdict::Fine, "held for {held} ms");
            assert!(
                rig.watch.quiet_for() <= Duration::from_secs(3),
                "a turn counts for a second at most: {:?}",
                rig.watch.quiet_for()
            );
        }
        rig.look.done += 1;
        rig.turn(16);
        assert_eq!(rig.watch.quiet_for(), Duration::ZERO, "a frame finished");
        assert_eq!(rig.draws, 3, "one small draw for each long turn");
    }

    #[test]
    fn a_gpu_with_nothing_to_finish_is_never_asked_about() {
        // Hidden, minimised, paused or held with nothing drawing, an ended
        // playlist, no scene: the last results were read and nothing is owed.
        let mut rig = Rig::playing();
        rig.look.waiting = false;
        assert_eq!(rig.run(33, 3600), None, "an hour of nothing");
        assert_eq!(rig.asked, 0, "and not one driver call");
    }

    #[test]
    fn a_slow_show_is_never_a_loss() {
        // A scene at 2.5 fps, a sleeping display at 20 fps, and one frame in
        // six seconds: each finishes something before the limit.
        for (turn, turns_per_frame, asked) in [(33, 12, false), (50, 1, false), (100, 60, true)] {
            let mut rig = Rig::playing();
            for frame in 0..400_u64 {
                for _ in 0..turns_per_frame {
                    assert_eq!(
                        rig.turn(turn),
                        Verdict::Fine,
                        "frame {frame} at {turn} ms x {turns_per_frame}"
                    );
                }
                rig.look.done += 1;
            }
            assert_eq!(rig.asked > 0, asked, "{turn} ms x {turns_per_frame}");
            assert_eq!(rig.draws, 0, "no draw is spent on it");
        }
    }

    #[test]
    fn results_that_never_came_are_checked_before_they_are_believed() {
        let mut rig = Rig::playing();
        rig.look.done = 0;
        let found = rig.run(16, 20);
        assert!(
            matches!(found, Some((_, Verdict::ResultsUseless))),
            "a driver whose timers do not work is not a lost GPU: {found:?}"
        );
        let mut rig = Rig::playing();
        rig.look.done = 0;
        rig.lands = false;
        assert!(
            matches!(rig.run(16, 20), Some((_, Verdict::Silent(_)))),
            "a context that hung on its first frame is"
        );
    }
}

// ============================================================================
// Module:       strobe_app::display_wake
// Description:  Wakes a display that is off while a show needs it, and says
//               when slow frames are the display's doing.
//
// Dependencies: strobe-diag (display_power); log; crate::awake
// ============================================================================

//! Waking the display for a show (D1167).
//!
//! The keep-awake request ([`crate::awake`]) stops a display from going off,
//! but a show that starts on a machine whose display has already timed out
//! finds it off, and Windows then composes at a third to a half of the refresh
//! rate: 18 to 23 fps on a ThinkPad T480 instead of 60, with the Spout and NDI
//! feeds slowed alike.
//!
//! - [`Waker`] decides. While the request is held and Windows reports the
//!   display off, it asks for a mouse event that moves nothing; if the display
//!   is still off two seconds later, for one step out and one back; then it
//!   gives up until the display has been on again, or another show begins. So
//!   an off display costs two events, never a stream. A display that is on
//!   costs none, whatever the operator's mouse is doing.
//! - **It waits [`GRACE`] first**, so a display on its way on by itself (the
//!   operator just touched the mouse) is left to it.
//! - **It never acts on a session nobody could see**: locked, over Remote
//!   Desktop, or switched away from. It looks again every [`RECHECK`].
//! - **A display turned off again within [`SETTLED`] of a wake is left off.**
//!   Idle timeouts are held off by the request, so someone, or something,
//!   meant it.
//! - [`SlowWatch`] notices frames arriving well under the refresh rate while
//!   the GPU and CPU have time to spare and the display is off. The log says so
//!   once each time the display goes off, and Diagnostics while it lasts.
//!
//! Both are pure functions of the clock and what they are told; [`Display`]
//! holds them, the watch on Windows' report, and the logging. The report is one
//! atomic load, so an unchanged state costs a comparison.

use crate::awake::Why;
use std::time::{Duration, Instant};
use strobe_diag::display_power::{self, DisplayState, DisplayWatch, Nudge, SessionView};

/// How long the display must be off before it is woken.
pub const GRACE: Duration = Duration::from_secs(1);

/// How long a nudge gets to turn the display on before the next step.
pub const PATIENCE: Duration = Duration::from_secs(2);

/// How often a session that cannot be woken is looked at again.
pub const RECHECK: Duration = Duration::from_secs(5);

/// A display that goes off again this soon after a wake was turned off on
/// purpose.
pub const SETTLED: Duration = Duration::from_secs(60);

/// What [`Waker::step`] came to. Every value is something to log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Send this event.
    Nudge(Nudge),
    /// The display is off, and this session cannot wake it.
    Blocked(SessionView),
    /// The display was turned off again right after a wake: left alone.
    LeftOff,
    /// The display stayed off after both events.
    GaveUp,
    /// The display came on, this long after it was found off.
    Back(Duration),
}

/// Where one stretch of the display being off has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Nothing sent yet.
    Waiting,
    /// [`Nudge::Still`] was sent.
    Nudged,
    /// [`Nudge::OutAndBack`] was sent too.
    Moved,
    /// Left as it is until the display comes on.
    Done,
}

/// One stretch of the display being off.
#[derive(Debug, Clone, Copy)]
struct Off {
    since: Instant,
    stage: Stage,
    /// Nothing happens before this.
    next: Instant,
    /// The session that could not be woken, already said.
    blocked: Option<SessionView>,
}

impl Off {
    fn new(now: Instant) -> Self {
        Self {
            since: now,
            stage: Stage::Waiting,
            next: now + GRACE,
            blocked: None,
        }
    }
}

/// Decides when to wake the display.
#[derive(Debug, Default)]
pub struct Waker {
    off: Option<Off>,
    /// When the display last came on after a nudge.
    woke: Option<Instant>,
}

impl Waker {
    /// One look at `now`: `holding` is whether a show holds the keep-awake
    /// request. `session` is asked only when an event is about to be sent.
    pub fn step(
        &mut self,
        now: Instant,
        display: DisplayState,
        holding: bool,
        session: impl FnOnce() -> SessionView,
    ) -> Option<Step> {
        match display {
            DisplayState::On | DisplayState::Dimmed => return self.came_on(now),
            DisplayState::Unknown => {
                self.off = None;
                return None;
            }
            DisplayState::Off => {}
        }
        if !holding {
            // A show that starts later finds the display off afresh.
            self.off = None;
            return None;
        }
        let off = self.off.get_or_insert_with(|| Off::new(now));
        if now < off.next {
            return None;
        }
        let nudge = match off.stage {
            Stage::Done => return None,
            Stage::Moved => {
                off.stage = Stage::Done;
                return Some(Step::GaveUp);
            }
            Stage::Nudged => Nudge::OutAndBack,
            Stage::Waiting => {
                if self
                    .woke
                    .is_some_and(|at| off.since.saturating_duration_since(at) < SETTLED)
                {
                    off.stage = Stage::Done;
                    return Some(Step::LeftOff);
                }
                Nudge::Still
            }
        };
        match session() {
            SessionView::Open => {}
            view @ (SessionView::Locked
            | SessionView::Remote
            | SessionView::Disconnected
            | SessionView::Unknown) => {
                off.next = now + RECHECK;
                return (off.blocked.replace(view) != Some(view)).then_some(Step::Blocked(view));
            }
        }
        off.stage = match nudge {
            Nudge::Still => Stage::Nudged,
            Nudge::OutAndBack => Stage::Moved,
        };
        off.next = now + PATIENCE;
        Some(Step::Nudge(nudge))
    }

    /// The display is on at `now`. Only one that came on within a nudge's
    /// time counts as woken by it.
    fn came_on(&mut self, now: Instant) -> Option<Step> {
        let off = self.off.take()?;
        match off.stage {
            Stage::Waiting if off.blocked.is_none() => return None,
            Stage::Waiting | Stage::Done => {}
            Stage::Nudged | Stage::Moved => self.woke = Some(now),
        }
        Some(Step::Back(now.saturating_duration_since(off.since)))
    }
}

/// What the output's frames look like, for [`SlowWatch`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pace {
    /// Whether the output window is shown: a hidden one is paced by a timer.
    pub shown: bool,
    /// Smoothed frames per second.
    pub fps: f32,
    /// The refresh period in milliseconds.
    pub period_ms: f32,
    /// Smoothed GPU milliseconds a frame, when measured.
    pub gpu_ms: Option<f32>,
    /// Smoothed CPU milliseconds a frame.
    pub cpu_ms: f32,
}

/// Under this part of the refresh rate, frames count as slow.
const SLOW: f32 = 0.75;

/// How long frames must be slow before it is said.
const LASTING: Duration = Duration::from_secs(5);

impl Pace {
    /// The refresh rate the period stands for.
    fn refresh(self) -> f32 {
        1000.0 / self.period_ms.max(1.0)
    }

    /// Whether frames arrive well under the refresh rate although the work
    /// for one fits in a refresh. Without a GPU time it cannot be told.
    pub fn unexplained(self) -> bool {
        self.shown
            && self.fps > 0.0
            && self.fps < self.refresh() * SLOW
            && self
                .gpu_ms
                .is_some_and(|gpu| gpu + self.cpu_ms < self.period_ms)
    }
}

/// Notices frames slowed by a display that is off.
#[derive(Debug, Default)]
pub struct SlowWatch {
    since: Option<Instant>,
    /// Already said for this stretch of the display being off.
    said: bool,
    slowed: bool,
}

impl SlowWatch {
    /// One look at `now`. Returns `true` when it should be said: once for
    /// each time the display goes off.
    pub fn step(&mut self, now: Instant, display: DisplayState, pace: Pace) -> bool {
        match display {
            DisplayState::Off => {}
            DisplayState::On | DisplayState::Dimmed | DisplayState::Unknown => {
                *self = Self::default();
                return false;
            }
        }
        if !pace.unexplained() {
            self.since = None;
            self.slowed = false;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        self.slowed = now.saturating_duration_since(since) >= LASTING;
        self.slowed && !std::mem::replace(&mut self.said, true)
    }

    /// Whether frames are being slowed now.
    pub fn slowed(&self) -> bool {
        self.slowed
    }
}

/// The display as Diagnostics shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    /// Windows has not said, or this is not Windows.
    Unknown,
    /// On, or dimmed.
    On,
    /// Off, with the output not seen to be slow for it.
    Off,
    /// Off, and the output's frames are slow for it.
    Slowed,
}

impl Reading {
    /// The words Diagnostics uses.
    pub fn words(self) -> &'static str {
        match self {
            Self::Unknown => "not reported",
            Self::On => "on",
            Self::Off => "off: Windows may slow the output until it is on",
            Self::Slowed => {
                "off, and slowing the output (the GPU and CPU have time to spare): move the \
                 mouse to wake it"
            }
        }
    }

    /// Whether the display is off.
    pub fn is_off(self) -> bool {
        match self {
            Self::Unknown | Self::On => false,
            Self::Off | Self::Slowed => true,
        }
    }
}

/// The display's state, followed once a control-window frame.
#[derive(Debug)]
pub struct Display {
    watch: Option<DisplayWatch>,
    /// `STROBE_FAULT=display-off`: the display is taken to be off.
    pretend_off: bool,
    waker: Waker,
    slow: SlowWatch,
}

impl Display {
    /// Starts listening for the display's state. `pretend_off` takes it to be
    /// off for the whole run, to exercise the path on a machine in use.
    pub fn new(pretend_off: bool) -> Self {
        let watch = match DisplayWatch::new() {
            Ok(watch) => Some(watch),
            Err(error) => {
                log::info!(
                    "display: whether it is on is not watched, so one that is off is not woken: \
                     {error}"
                );
                None
            }
        };
        Self {
            watch,
            pretend_off,
            waker: Waker::default(),
            slow: SlowWatch::default(),
        }
    }

    fn state(&self) -> DisplayState {
        if self.pretend_off {
            return DisplayState::Off;
        }
        self.watch
            .as_ref()
            .map_or(DisplayState::Unknown, DisplayWatch::state)
    }

    /// Wakes the display if a show needs it (`why` holds the keep-awake
    /// request), and logs what is worth saying.
    pub fn follow(&mut self, now: Instant, why: Option<Why>, pace: Pace) {
        let state = self.state();
        let step = self
            .waker
            .step(now, state, why.is_some(), display_power::session);
        match step {
            Some(Step::Nudge(nudge)) => send(nudge, why),
            Some(Step::Blocked(view)) => log::warn!(
                "display: off, and not woken: {}. Windows slows every frame until it is on, \
                 shared feeds included (D1167)",
                blocked_words(view)
            ),
            Some(Step::LeftOff) => log::warn!(
                "display: off again within a minute of being woken, so it is left off. Windows \
                 slows every frame until it is on; move the mouse to wake it (D1167)"
            ),
            Some(Step::GaveUp) => log::warn!(
                "display: still off after two mouse events, so Strobe leaves it. Windows slows \
                 every frame until it is on; move the mouse, or check that the display has \
                 power (D1167)"
            ),
            Some(Step::Back(after)) => log::info!(
                "display: on again, {:.1} s after it was found off (D1167)",
                after.as_secs_f32()
            ),
            None => {}
        }
        if self.slow.step(now, state, pace) {
            log::warn!(
                "display: frames arrive at {:.0} fps of {:.0} while one needs only {:.1} ms of \
                 GPU and {:.1} ms of CPU time. The display is off, and Windows composes slowly \
                 until it is on; the scene is not the cause (D1167)",
                pace.fps,
                pace.refresh(),
                pace.gpu_ms.unwrap_or_default(),
                pace.cpu_ms
            );
        }
    }

    /// What Diagnostics shows.
    pub fn reading(&self) -> Reading {
        match self.state() {
            DisplayState::Unknown => Reading::Unknown,
            DisplayState::On | DisplayState::Dimmed => Reading::On,
            DisplayState::Off if self.slow.slowed() => Reading::Slowed,
            DisplayState::Off => Reading::Off,
        }
    }
}

/// Sends `nudge` and says so.
fn send(nudge: Nudge, why: Option<Why>) {
    let what = match nudge {
        Nudge::Still => "with a mouse event that moves nothing",
        Nudge::OutAndBack => "again, with the pointer moved one step and back",
    };
    let reason = why.map_or("a show needs it", Why::words);
    if display_power::nudge(nudge) {
        log::info!("display: off while {reason}; waking it {what} (D1167)");
    } else {
        log::warn!("display: off while {reason}; Windows refused to wake it {what} (D1167)");
    }
}

/// Why this session cannot wake the display.
fn blocked_words(view: SessionView) -> &'static str {
    match view {
        SessionView::Open => "the session is open",
        SessionView::Locked => "the session is locked; unlock it",
        SessionView::Remote => {
            "this session is shown over Remote Desktop, which cannot turn the computer's own \
             display on"
        }
        SessionView::Disconnected => "another user's session has the screen",
        SessionView::Unknown => "Windows would not say whether the session is locked",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    const SECOND: Duration = Duration::from_secs(1);

    /// Runs `waker` on an off display every 100 ms for `seconds` from `from`,
    /// with a show up, and collects what it did.
    fn off_for(waker: &mut Waker, from: Instant, seconds: u32, session: SessionView) -> Vec<Step> {
        (0..seconds * 10)
            .filter_map(|i| {
                let now = from + Duration::from_millis(100) * i;
                waker.step(now, DisplayState::Off, true, || session)
            })
            .collect()
    }

    fn open() -> SessionView {
        SessionView::Open
    }

    #[test]
    fn a_display_that_is_on_or_unknown_is_never_nudged() -> Result<()> {
        let mut waker = Waker::default();
        let now = Instant::now();
        for state in [
            DisplayState::On,
            DisplayState::Dimmed,
            DisplayState::Unknown,
        ] {
            for i in 0..600 {
                let step = waker.step(now + SECOND * i, state, true, open);
                assert_eq!(step, None, "{state:?}: nothing sent");
            }
        }
        Ok(())
    }

    #[test]
    fn an_off_display_gets_two_events_then_none() -> Result<()> {
        let steps = off_for(
            &mut Waker::default(),
            Instant::now(),
            3600,
            SessionView::Open,
        );
        assert_eq!(
            steps,
            [
                Step::Nudge(Nudge::Still),
                Step::Nudge(Nudge::OutAndBack),
                Step::GaveUp
            ],
            "an hour of an off display is two events"
        );
        Ok(())
    }

    #[test]
    fn an_off_display_is_left_alone_until_a_show_needs_it() -> Result<()> {
        let mut waker = Waker::default();
        let now = Instant::now();
        for i in 0..60 {
            let step = waker.step(now + SECOND * i, DisplayState::Off, false, open);
            assert_eq!(step, None, "no show, no event");
        }
        let start = now + SECOND * 60;
        assert_eq!(
            waker.step(start, DisplayState::Off, true, open),
            None,
            "the grace comes first"
        );
        assert_eq!(
            waker.step(start + GRACE, DisplayState::Off, true, open),
            Some(Step::Nudge(Nudge::Still)),
            "then the wake"
        );
        Ok(())
    }

    #[test]
    fn a_display_the_operator_wakes_in_the_grace_is_not_ours() -> Result<()> {
        let mut waker = Waker::default();
        let now = Instant::now();
        waker.step(now, DisplayState::Off, true, open);
        assert_eq!(
            waker.step(now + SECOND / 2, DisplayState::On, true, open),
            None,
            "nothing was sent, so nothing is claimed"
        );
        Ok(())
    }

    #[test]
    fn a_display_put_off_again_after_a_wake_is_left_off() -> Result<()> {
        let mut waker = Waker::default();
        let now = Instant::now();
        waker.step(now, DisplayState::Off, true, open);
        waker.step(now + GRACE, DisplayState::Off, true, open);
        assert_eq!(
            waker.step(now + SECOND * 2, DisplayState::On, true, open),
            Some(Step::Back(SECOND * 2)),
            "woken"
        );
        let again = now + SECOND * 20;
        assert_eq!(
            off_for(&mut waker, again, 30, SessionView::Open),
            [Step::LeftOff],
            "someone meant it: no event"
        );
        // On again by hand; much later it goes off once more.
        waker.step(again + SECOND * 40, DisplayState::On, true, open);
        assert_eq!(
            off_for(&mut waker, again + SECOND * 90, 2, SessionView::Open),
            [Step::Nudge(Nudge::Still)],
            "the hand's own wake does not count as Strobe's"
        );
        Ok(())
    }

    #[test]
    fn a_session_nobody_sees_is_never_nudged_and_said_once() -> Result<()> {
        let now = Instant::now();
        for view in [
            SessionView::Locked,
            SessionView::Remote,
            SessionView::Disconnected,
            SessionView::Unknown,
        ] {
            let mut waker = Waker::default();
            assert_eq!(
                off_for(&mut waker, now, 600, view),
                [Step::Blocked(view)],
                "said once, nothing sent"
            );
            assert_eq!(
                waker.step(now + SECOND * 606, DisplayState::Off, true, open),
                Some(Step::Nudge(Nudge::Still)),
                "{view:?}: woken once the session is open"
            );
        }
        Ok(())
    }

    #[test]
    fn a_session_locked_after_the_first_event_stops_the_second() -> Result<()> {
        let mut waker = Waker::default();
        let now = Instant::now();
        waker.step(now, DisplayState::Off, true, open);
        waker.step(now + GRACE, DisplayState::Off, true, open);
        assert_eq!(
            off_for(&mut waker, now + GRACE + PATIENCE, 60, SessionView::Locked),
            [Step::Blocked(SessionView::Locked)],
            "no event"
        );
        Ok(())
    }

    /// The T480 with its display off: the rate measured, with a light
    /// scene's times.
    const T480_OFF: Pace = Pace {
        shown: true,
        fps: 21.0,
        period_ms: 16.7,
        gpu_ms: Some(3.0),
        cpu_ms: 1.5,
    };

    #[test]
    fn slow_frames_with_the_display_off_are_said_once_each_time() -> Result<()> {
        let mut slow = SlowWatch::default();
        let now = Instant::now();
        let mut said = 0;
        for i in 0..600 {
            let at = now + Duration::from_millis(100) * i;
            said += u32::from(slow.step(at, DisplayState::Off, T480_OFF));
            assert_eq!(slow.slowed(), i >= 50, "slowed after five seconds");
        }
        assert_eq!(said, 1, "once");
        assert!(
            !slow.step(now + SECOND * 60, DisplayState::On, T480_OFF),
            "on: nothing to say"
        );
        assert!(!slow.slowed(), "and not slowed by it");
        Ok(())
    }

    #[test]
    fn slow_frames_with_another_cause_are_not_blamed_on_the_display() -> Result<()> {
        assert!(T480_OFF.unexplained(), "the measured case");
        let desktop = Pace {
            fps: 30.0,
            ..T480_OFF
        };
        assert!(desktop.unexplained(), "30 of 60 fps, the desktop's case");
        let heavy = Pace {
            gpu_ms: Some(45.0),
            ..T480_OFF
        };
        assert!(!heavy.unexplained(), "a heavy scene");
        let busy = Pace {
            cpu_ms: 40.0,
            ..T480_OFF
        };
        assert!(!busy.unexplained(), "a slow CPU");
        let untimed = Pace {
            gpu_ms: None,
            ..T480_OFF
        };
        assert!(!untimed.unexplained(), "no GPU timer");
        let full = Pace {
            fps: 59.0,
            ..T480_OFF
        };
        assert!(!full.unexplained(), "full rate");
        let hidden = Pace {
            shown: false,
            ..T480_OFF
        };
        assert!(!hidden.unexplained(), "a hidden output");
        Ok(())
    }
}

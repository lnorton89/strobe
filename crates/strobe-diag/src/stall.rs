// ============================================================================
// Module:       strobe_diag::stall
// Description:  A watchdog for a frozen frame loop: the loop beats, a thread
//               notices it stopped, logs it, and asks for a dump.
//
// Dependencies: strobe_diag::{context, crash, logger, report, paths, diag}
// ============================================================================

//! A watchdog for a frozen frame loop (R-13).
//!
//! The capture watchdogs watch their own threads and the monitor watches
//! its connection; nothing watched the event loop. A driver call, a shader
//! compile or a deadlock that froze the projector left a log whose last
//! line was an ordinary `perf:` line.
//!
//! The loop calls [`beat`] each turn: one relaxed counter increment and one
//! relaxed store of a phase label, nothing else on the frame path.
//! [`start`] runs a thread that looks at the counter each second. With the
//! numbers in [`Watch`]:
//!
//! - after [`LOG_AFTER`] without a beat it logs once at ERROR, "frame loop
//!   stalled for N s: scene, pass, phase", and flushes the log;
//! - after [`DUMP_AFTER`] it asks the crash monitor for a minidump of the
//!   live process ([`crate::crash::request_stall_dump`]) and a
//!   `stall-*.txt`, and does **not** abort: a freeze that clears is only a
//!   hitch, and a long one deserves evidence, not a restart;
//! - after [`crate::restart::RESTART_AFTER`] it asks [`crate::restart`]
//!   whether a driver reset froze the loop for good, and if Windows logged
//!   one, starts a replacement and ends the frozen process (R-07, D983);
//! - when the beats come back it logs the recovery and the stall's length.
//!
//! The watchdog is armed by the first beat, so a slow start (the context,
//! the first scene) is not a stall, and [`disarm`] ends it for a shutdown.
//! A machine that was asleep is not a stall either: a tick that took far
//! longer than its second forgives what it could not see. Dragging the
//! window by its title bar holds Windows' event loop in a modal loop and
//! shows up here as a stall; the log line names the phase, and the dump
//! after ten seconds of it is harmless.
//!
//! [`Watch`] is the state machine, a pure function of the beat count and
//! the time, tested like `recovery.rs`.

use crate::report::{self, CrashReport};
use crate::restart;
use crate::{context, crash, logger, paths};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How long without a beat before the stall is logged.
pub const LOG_AFTER: Duration = Duration::from_secs(3);

/// How long without a beat before a dump is asked for.
pub const DUMP_AFTER: Duration = Duration::from_secs(10);

/// How often the watchdog looks.
const TICK: Duration = Duration::from_secs(1);

/// A tick that took this much longer than [`TICK`] was a suspended
/// machine, not a frozen loop.
const SUSPEND_GAP: Duration = Duration::from_secs(3);

/// What the frame loop was doing when it last said so. The label travels
/// as a number so that saying it is one store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    /// Between turns of the event loop.
    Idle = 0,
    /// The loop's housekeeping: monitors, watchers, imports, pending work.
    Housekeeping = 1,
    /// Loading a scene.
    Load = 2,
    /// Compiling a scene's shaders.
    Compile = 3,
    /// Drawing the control window.
    ControlRedraw = 4,
    /// Rendering a scene frame.
    Render = 5,
    /// Presenting and swapping the output.
    Swap = 6,
    /// Rebuilding after a lost context.
    Recovery = 7,
}

impl Phase {
    const ALL: [Self; 8] = [
        Self::Idle,
        Self::Housekeeping,
        Self::Load,
        Self::Compile,
        Self::ControlRedraw,
        Self::Render,
        Self::Swap,
        Self::Recovery,
    ];

    /// The label in the log and the report.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Idle => "between turns",
            Self::Housekeeping => "housekeeping",
            Self::Load => "scene load",
            Self::Compile => "shader compile",
            Self::ControlRedraw => "control redraw",
            Self::Render => "scene frame",
            Self::Swap => "present and swap",
            Self::Recovery => "context recovery",
        }
    }

    fn from_number(number: u8) -> Self {
        Self::ALL
            .into_iter()
            .find(|phase| *phase as u8 == number)
            .unwrap_or(Self::Idle)
    }
}

static BEATS: AtomicU64 = AtomicU64::new(0);
static PHASE: AtomicU8 = AtomicU8::new(Phase::Idle as u8);
static DISARMED: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);

/// The frame loop is alive and is now in `phase`. Call once per turn.
pub fn beat(phase: Phase) {
    PHASE.store(phase as u8, Ordering::Relaxed);
    BEATS.fetch_add(1, Ordering::Relaxed);
}

/// The frame loop is now in `phase`, without counting a turn.
pub fn enter(phase: Phase) {
    PHASE.store(phase as u8, Ordering::Relaxed);
}

/// The phase the frame loop last said it was in.
pub fn current_phase() -> Phase {
    Phase::from_number(PHASE.load(Ordering::Relaxed))
}

/// Stops the watchdog from reporting: the show is closing, and closing can
/// take a while.
pub fn disarm() {
    DISARMED.store(true, Ordering::Relaxed);
}

/// What the watchdog decided at one look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing to do.
    Nothing,
    /// No beat for [`LOG_AFTER`]: say so, once.
    Stalled(Duration),
    /// No beat for [`DUMP_AFTER`]: ask for the dump, once.
    Dump(Duration),
    /// No beat for [`crate::restart::RESTART_AFTER`]: see whether a driver
    /// reset froze the loop for good, once (R-07).
    Restart(Duration),
    /// The beats came back after a stall that lasted this long.
    Recovered(Duration),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Running,
    Logged,
    Dumped,
    Restarted,
}

/// The stall state machine: feed it the beat count and the time of each
/// look.
#[derive(Debug, Clone)]
pub struct Watch {
    beats: u64,
    /// When the beat count last changed (or the watch was forgiven).
    since: Duration,
    stage: Stage,
}

impl Default for Watch {
    fn default() -> Self {
        Self {
            beats: 0,
            since: Duration::ZERO,
            stage: Stage::Running,
        }
    }
}

impl Watch {
    /// One look, `now` after some fixed start. Nothing is reported until
    /// the first beat has been seen.
    pub fn observe(&mut self, beats: u64, now: Duration) -> Verdict {
        if beats == 0 {
            self.since = now;
            return Verdict::Nothing;
        }
        if beats != self.beats {
            self.beats = beats;
            let stalled = now.saturating_sub(self.since);
            self.since = now;
            let stage = std::mem::replace(&mut self.stage, Stage::Running);
            return match stage {
                Stage::Running => Verdict::Nothing,
                Stage::Logged | Stage::Dumped | Stage::Restarted => Verdict::Recovered(stalled),
            };
        }
        let stalled = now.saturating_sub(self.since);
        match self.stage {
            Stage::Running if stalled >= LOG_AFTER => {
                self.stage = Stage::Logged;
                Verdict::Stalled(stalled)
            }
            Stage::Logged if stalled >= DUMP_AFTER => {
                self.stage = Stage::Dumped;
                Verdict::Dump(stalled)
            }
            Stage::Dumped if stalled >= restart::RESTART_AFTER => {
                self.stage = Stage::Restarted;
                Verdict::Restart(stalled)
            }
            Stage::Running | Stage::Logged | Stage::Dumped | Stage::Restarted => Verdict::Nothing,
        }
    }

    /// Starts the count again from `now`: a stretch the watchdog could not
    /// see (a suspended machine, a disarmed show) is not a stall.
    pub fn forgive(&mut self, now: Duration) {
        self.since = now;
        self.stage = Stage::Running;
    }
}

/// Starts the watchdog thread. Safe to call more than once; later calls do
/// nothing. A thread that cannot be made is logged, and the show runs
/// without a watchdog.
pub fn start() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("strobe-stall-watch".to_string())
        .spawn(watch_loop);
    if let Err(error) = spawned {
        log::warn!("no frame-loop watchdog: {error}");
    }
}

fn watch_loop() {
    let started = Instant::now();
    let mut watch = Watch::default();
    let mut last = started;
    loop {
        std::thread::sleep(TICK);
        let at = Instant::now();
        let now = at.duration_since(started);
        let gap = at.duration_since(last);
        last = at;
        if DISARMED.load(Ordering::Relaxed) || gap >= TICK + SUSPEND_GAP {
            watch.forgive(now);
            continue;
        }
        match watch.observe(BEATS.load(Ordering::Relaxed), now) {
            Verdict::Nothing => {}
            Verdict::Stalled(length) => {
                log::error!("{}", headline(length));
                logger::flush(Duration::from_millis(500));
            }
            Verdict::Dump(length) => take_dump(length),
            Verdict::Restart(length) => {
                restart::on_stall(&restart::System, length);
            }
            Verdict::Recovered(length) => {
                log::warn!(
                    "frame loop recovered after a stall of {:.1} s",
                    length.as_secs_f64()
                );
            }
        }
        // Only the sleep is timed for the suspend check: a dump that took
        // this thread twenty seconds is not a machine that slept, and must
        // not forgive the stall and lose its recovery line.
        last = Instant::now();
    }
}

/// "frame loop stalled for N s: scene, pass, phase", from what the context
/// holds. Never waits for the facts: a loop frozen with them locked is one
/// of the things this exists to catch.
fn headline(length: Duration) -> String {
    let facts = context::try_snapshot().unwrap_or_default();
    let fact = |key: &str| {
        facts
            .iter()
            .find(|(name, _)| name == key)
            .map_or("unknown", |(_, value)| value.as_str())
    };
    let playing = fact(context::SCENE);
    let scene = match fact(context::PREVIEWED) {
        "unknown" => playing.to_string(),
        previewed => format!("{playing} (and {previewed} in the preview)"),
    };
    describe(
        length,
        &scene,
        fact("pass"),
        fact("frame"),
        Phase::from_number(PHASE.load(Ordering::Relaxed)),
    )
}

/// The headline's words.
fn describe(length: Duration, scene: &str, pass: &str, frame: &str, phase: Phase) -> String {
    format!(
        "frame loop stalled for {} s: scene {scene}, pass {pass}, frame {frame}, phase: {}",
        length.as_secs(),
        phase.name()
    )
}

/// The dump step: the monitor's minidump and report when it can, else a
/// report of our own with the log tail.
fn take_dump(length: Duration) {
    let headline = headline(length);
    if crash::request_stall_dump(&headline) {
        log::error!(
            "frame loop still stalled after {} s: asked the monitor for a minidump, stall-*.dmp in the crashes folder",
            length.as_secs()
        );
        return;
    }
    let report = CrashReport {
        kind: "frame loop stall".to_string(),
        headline,
        details: vec![(
            "note".to_string(),
            "no minidump (the monitor is off, or cannot dump a live process here); the process \
             was not stopped"
                .to_string(),
        )],
        context: context::try_snapshot().unwrap_or_default(),
        failures: Vec::new(),
        log: logger::try_recent_lines(crate::panic_hook::LOG_TAIL),
        backtrace: None,
        probe_system: false,
    };
    let dir = paths::crashes_dir();
    let written = report::claim_named(&dir, "stall", "")
        .and_then(|stem| report::write_text(&dir, &stem, &report.render()));
    match written {
        Ok(path) => log::error!(
            "frame loop still stalled after {} s: wrote {}",
            length.as_secs(),
            path.display()
        ),
        Err(error) => log::error!("frame loop stall report not written: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn secs(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    #[test]
    fn nothing_is_reported_before_the_first_beat() -> Result<()> {
        let mut watch = Watch::default();
        for second in 0..30 {
            assert_eq!(
                watch.observe(0, secs(second)),
                Verdict::Nothing,
                "a slow start is not a stall (second {second})"
            );
        }
        Ok(())
    }

    #[test]
    fn a_loop_that_beats_is_never_reported() -> Result<()> {
        let mut watch = Watch::default();
        for second in 1..60 {
            assert_eq!(
                watch.observe(second, secs(second)),
                Verdict::Nothing,
                "second {second}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_stall_is_logged_once_then_dumped_once_then_recovery_is_logged() -> Result<()> {
        let mut watch = Watch::default();
        assert_eq!(watch.observe(5, secs(1)), Verdict::Nothing, "alive");
        let mut said = Vec::new();
        for second in 2..=20 {
            let verdict = watch.observe(5, secs(second));
            if verdict != Verdict::Nothing {
                said.push((second, verdict));
            }
        }
        assert_eq!(
            said,
            vec![
                (4, Verdict::Stalled(secs(3))),
                (11, Verdict::Dump(secs(10))),
                (16, Verdict::Restart(secs(15)))
            ],
            "logged after three seconds, dumped after ten, restart considered after fifteen, each once"
        );
        assert_eq!(
            watch.observe(6, secs(21)),
            Verdict::Recovered(secs(20)),
            "the beats came back after the whole stall"
        );
        assert_eq!(
            watch.observe(7, secs(22)),
            Verdict::Nothing,
            "and it is over"
        );
        Ok(())
    }

    #[test]
    fn a_stall_that_clears_before_the_dump_is_only_logged() -> Result<()> {
        let mut watch = Watch::default();
        watch.observe(1, secs(1));
        let verdicts: Vec<Verdict> = (2..=5)
            .map(|second| watch.observe(1, secs(second)))
            .collect();
        assert_eq!(
            verdicts,
            vec![
                Verdict::Nothing,
                Verdict::Nothing,
                Verdict::Stalled(secs(3)),
                Verdict::Nothing
            ],
            "logged at three seconds"
        );
        assert_eq!(
            watch.observe(2, secs(6)),
            Verdict::Recovered(secs(5)),
            "recovered, no dump"
        );
        Ok(())
    }

    #[test]
    fn a_forgiven_stretch_is_not_a_stall() -> Result<()> {
        let mut watch = Watch::default();
        watch.observe(1, secs(1));
        // The machine slept for an hour.
        watch.forgive(secs(3600));
        assert_eq!(
            watch.observe(1, secs(3601)),
            Verdict::Nothing,
            "one second on"
        );
        assert_eq!(
            watch.observe(1, secs(3603)),
            Verdict::Stalled(secs(3)),
            "counted from the forgiveness"
        );
        Ok(())
    }

    #[test]
    fn the_headline_names_the_scene_pass_frame_and_phase() -> Result<()> {
        let text = describe(secs(4), "cathedral", "2", "900", Phase::Compile);
        for needle in [
            "stalled for 4 s",
            "cathedral",
            "pass 2",
            "frame 900",
            "shader compile",
        ] {
            assert!(text.contains(needle), "missing `{needle}` in: {text}");
        }
        Ok(())
    }

    #[test]
    fn every_phase_survives_the_trip_through_a_number() -> Result<()> {
        for phase in Phase::ALL {
            assert_eq!(
                Phase::from_number(phase as u8),
                phase,
                "{} did not round-trip",
                phase.name()
            );
        }
        assert_eq!(
            Phase::from_number(200),
            Phase::Idle,
            "an unknown number is idle"
        );
        Ok(())
    }
}

// ============================================================================
// Module:       strobe_diag::restart
// Description:  What the stall watchdog does when a driver reset has left
//               the frame loop frozen for good: confirm the reset, say so,
//               start a replacement and end the frozen process.
//
// Dependencies: strobe_diag::{crash, failure, logger, native}
// ============================================================================

//! Restarting after a driver reset that froze the loop (R-07, D983).
//!
//! A native OpenGL context on AMD's Windows driver is made without
//! `WGL_ARB_create_context_robustness`, so a Windows TDR (event 4101,
//! "stopped responding and has successfully recovered") is never reported
//! to the app. Measured on an RX 580: the next driver call from the main
//! thread, a `SwapBuffers` in `atio6axx.dll`, never returns. Nothing in
//! the process can recover a thread that is stuck inside the driver, so
//! the recovery has to come from outside the thread: the stall watchdog
//! ([`crate::stall`]), which runs on a healthy thread of its own.
//!
//! After [`RESTART_AFTER`] without a beat the watchdog calls [`on_stall`],
//! which:
//!
//! 1. **confirms a reset happened.** A freeze alone is not enough: a long
//!    shader compile and a deadlock freeze the loop too, and restarting a
//!    show that would have come back is worse than waiting. The check is
//!    Windows' own record: a System-log event 4101 (a display driver
//!    timeout and reset) newer than the stall's start ([`World::reset_logged`]).
//!    `STROBE_FAULT=freeze@N` stands in for it in tests ([`assume_reset`]).
//! 2. **decides** ([`decide`], a pure function of the facts): a launcher
//!    that restarts Strobe on exit (`--fullscreen`, D450) is left to it, so
//!    two copies never start; otherwise a replacement is launched with the
//!    same arguments, up to [`MAX_RESTARTS`] times in a row, because a
//!    scene that resets the GPU every time would otherwise loop.
//! 3. **reports** plainly through [`crate::failure`], what happened and
//!    what the operator should do, before anything is ended.
//! 4. **starts the replacement**, which waits for this process to end
//!    ([`wait_for_predecessor`]) so the two never hold the windows and
//!    ports together, says goodbye to the crash monitor so the exit is not
//!    reported as unexplained, and **ends this process** with
//!    `TerminateProcess`, since an ordinary exit would run DLL detach code
//!    in the driver that the main thread is stuck in.
//!
//! The replacement is a normal start: it reopens the last scene and the
//! playlist's resume point (P-12). The run marker (R-11) shows that the
//! previous run died, so the scene that was playing is not reloaded if the
//! driver blamed it twice, which is what stops a scene that resets the GPU
//! at the same moment every time from becoming a restart loop.
//!
//! What is not done: on a context that *is* robust (ANGLE on Direct3D 11,
//! Mesa, NVIDIA's WGL) the reset is reported to the app, and the app's own
//! context rebuild (`strobe_app::recovery`, D66) handles it without a restart.
//!
//! Everything that touches the world sits behind [`World`], so the
//! sequence is a unit test with a fake and no process is started or ended.

use crate::{crash, failure, logger};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How long without a beat before the watchdog tries to restart. After the
/// ten seconds at which the minidump is taken ([`crate::stall::DUMP_AFTER`]),
/// so the evidence is on disk first.
pub const RESTART_AFTER: Duration = Duration::from_secs(15);

/// Replacements started in a row before the watchdog stops trying: the
/// fourth freeze is reported as one it cannot recover.
pub const MAX_RESTARTS: u32 = 3;

/// The count of replacements so far, set on the replacement's environment.
pub const RESTARTS_ENV: &str = "STROBE_RESTARTS";

/// The id of the process a replacement replaces, set on its environment.
pub const REPLACES_ENV: &str = "STROBE_REPLACES_PID";

/// The scenes the previous processes of a restart chain were playing when
/// they froze, a line each ([`parse_scene_list`]). The replacement does not load them from
/// the command line, the last session or a playlist cue (D983).
pub const QUARANTINE_ENV: &str = "STROBE_QUARANTINE";

/// Of the quarantined scenes, the ones set aside after a lost graphics
/// context while they were prepared (D1060), a line each. The others
/// were frozen on, which is a hang. A replacement is told which is which, so
/// its words stay true.
pub const SET_ASIDE_ENV: &str = "STROBE_SET_ASIDE";

/// Of the scenes set aside after a lost context, the ones that were playing
/// when it was lost and not being prepared (D1125), a line each.
pub const SET_ASIDE_PLAYING_ENV: &str = "STROBE_SET_ASIDE_PLAYING";

/// Scenes behind the one playing, previewed or prepared, when an earlier Strobe
/// of the chain froze and it could have been any of them, a line each
/// ([`is_unproven`], D1182, D1210).
pub const UNPROVEN_ENV: &str = "STROBE_UNPROVEN";

/// Every scene there at a freeze of the chain that could have been any of
/// several, the one playing too: one there at two of them is the likelier.
pub const SUSPECTS_ENV: &str = "STROBE_SUSPECTS";

/// What the last freeze came to, in the words of its report, for the
/// replacement to tell the operator the same ([`told`]).
pub const TOLD_ENV: &str = "STROBE_TOLD";

/// The scene that was playing when the last Strobe froze, blamed or not: a
/// replacement goes on with it, and not with what the command line began with.
pub const PLAYING_ENV: &str = "STROBE_PLAYING";

/// `1` when the output was blacked out as the last Strobe froze, `0` when not.
pub const BLACKOUT_ENV: &str = "STROBE_BLACKOUT";

/// Set to `1` on a replacement: the reset that ended its predecessor was
/// confirmed, so a freeze soon after the start stands on that
/// confirmation ([`STANDING_WINDOW`]).
pub const PREV_RESET_ENV: &str = "STROBE_PREV_RESET";

/// How long after its start a replacement's own freeze counts the earlier
/// confirmed reset as still standing. Windows writes no second event 4101
/// when the GPU is hung again so soon (measured on the RX 580, two runs);
/// after this long a freeze needs a reset of its own.
pub const STANDING_WINDOW: Duration = Duration::from_secs(120);

/// How long a replacement waits for the frozen process to end.
pub const PREDECESSOR_WAIT: Duration = Duration::from_secs(20);

/// How far back, beyond the stall's length, a reset event still counts: the
/// event is logged after the driver has recovered, and clocks differ a
/// little.
const EVENT_MARGIN: Duration = Duration::from_secs(10);

/// The launcher flag that says a launcher restarts Strobe after an exit
/// (D450).
const LAUNCHER_FLAG: &str = "--fullscreen";

/// Set by the fault injection that stands in for a reset event.
static ASSUMED: AtomicBool = AtomicBool::new(false);

/// Treat a reset as confirmed without asking Windows. Only
/// `STROBE_FAULT=freeze@N` calls it, so the whole path can be run on a
/// machine whose driver is healthy.
pub fn assume_reset() {
    ASSUMED.store(true, Ordering::SeqCst);
}

/// The facts [`decide`] works from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    /// Windows logged a display driver reset during the stall, or the
    /// reset that started this replacement still stands.
    pub reset_confirmed: bool,
    /// Replacements already started by the chain of restarts this process
    /// belongs to.
    pub restarts: u32,
    /// The command line says a launcher restarts Strobe on exit.
    pub under_launcher: bool,
}

/// What to do about a frozen loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Start a replacement and end this process.
    Relaunch,
    /// End this process and let the launcher start the replacement.
    ExitForLauncher,
    /// Do nothing; the text says why, for the operator.
    Stay(String),
}

/// The decision, a pure function of the facts.
pub fn decide(facts: Facts) -> Action {
    if !facts.reset_confirmed {
        return Action::Stay(
            "the loop is frozen but Windows has not logged a display driver reset, so it may \
             still be a long shader compile or a hang of another kind; Strobe was not restarted"
                .to_string(),
        );
    }
    if facts.restarts >= MAX_RESTARTS {
        return Action::Stay(format!(
            "Strobe was already restarted {} times after a driver reset and froze again; it \
             will not restart again",
            facts.restarts
        ));
    }
    if facts.under_launcher {
        Action::ExitForLauncher
    } else {
        Action::Relaunch
    }
}

/// The things [`on_stall`] does to the world.
pub trait World {
    /// Whether a display driver reset was logged in the last `within`.
    fn reset_logged(&self, within: Duration) -> bool;
    /// Whether this is a replacement, soon after its start, of a process
    /// that a confirmed reset froze ([`STANDING_WINDOW`]).
    fn reset_standing(&self) -> bool;
    /// The scene that was playing.
    fn scene(&self) -> Option<String>;
    /// The scenes being prepared then and not on the output.
    fn preparing(&self) -> Vec<String> {
        Vec::new()
    }
    /// The scene that was being drawn in the preview.
    fn previewed(&self) -> Option<String> {
        None
    }
    /// The scenes there at earlier freezes of this chain that could have been
    /// any of several ([`SUSPECTS_ENV`]).
    fn suspects(&self) -> Vec<String> {
        Vec::new()
    }
    /// The scenes already quarantined by earlier restarts of this chain.
    fn quarantined(&self) -> Vec<String>;
    /// How many replacements started before this process.
    fn restarts(&self) -> u32;
    /// Whether the command line says a launcher restarts Strobe.
    fn under_launcher(&self) -> bool;
    /// Starts a replacement, which will be the `restarts`th, that does what
    /// `verdict` says.
    fn start_replacement(&self, restarts: u32, verdict: &Verdict) -> std::io::Result<()>;
    /// Leaves word of the scenes nothing is proven of for the Strobe a
    /// launcher starts, which gets no environment from this one.
    fn leave_for_launcher(&self, _verdict: &Verdict) {}
    /// Tells the monitor and the log that the exit is on purpose.
    fn say_goodbye(&self);
    /// Ends this process; may return if Windows refuses.
    fn end_process(&self);
    /// Whether the loop is stuck in a swap, which compiles nothing, so
    /// waiting longer will not help (D1170).
    fn stuck_in_swap(&self) -> bool;
    /// Tells whoever is at the machine, in a box: the frozen window cannot.
    fn tell_operator(&self, text: &str);
}

/// What [`on_stall`] did, for the log and for tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A replacement was started and this process ended.
    Relaunched,
    /// This process ended for a launcher to restart.
    ExitedForLauncher,
    /// A replacement could not be started; this process was left alone.
    ReplacementFailed(String),
    /// Nothing was done.
    Stayed(String),
}

/// What a freeze comes to: whom the replacement skips, whom it is careful
/// with, and the words for both. One place, so that the report and what the
/// replacement does cannot differ (D1210).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdict {
    /// Skipped for the run: the chain's, and the one this freeze is put down to.
    pub quarantine: Vec<String>,
    /// There now, and behind the scene playing, with nothing proven.
    pub unproven: Vec<String>,
    /// All that were there, when it could have been any of several.
    pub suspects: Vec<String>,
    /// What to say.
    pub words: String,
}

/// Judges a freeze. A frozen loop does not say what the GPU was stuck on: the
/// scene playing, one in the preview and one being prepared are all in its
/// queue. One alone is blamed. Of several nobody is, and nobody loses a cue for
/// it, unless exactly one of them was among the suspects of an earlier freeze.
pub fn judge(world: &dyn World) -> Verdict {
    let playing = world.scene();
    let mut there: Vec<(String, &'static str)> = Vec::new();
    let preparing = world.preparing().into_iter();
    for (name, place) in playing
        .clone()
        .map(|name| (name, "on the output"))
        .into_iter()
        .chain(world.previewed().map(|name| (name, "in the preview")))
        .chain(preparing.map(|name| (name, "being prepared")))
    {
        if !there.iter().any(|(had, _)| *had == name) {
            there.push((name, place));
        }
    }
    let mut verdict = Verdict {
        quarantine: world.quarantined(),
        ..Verdict::default()
    };
    let earlier = world.suspects();
    let again: Vec<&str> = there
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| earlier.iter().any(|had| had == name))
        .collect();
    let (blamed, why) = match (there.as_slice(), again.as_slice()) {
        ([], _) => {
            verdict.words = "no scene was up, so none is skipped".to_string();
            return verdict;
        }
        ([(one, place)], _) => (Some(one.clone()), format!("{one} was {place}, alone")),
        (_, [one]) => (
            Some((*one).to_string()),
            format!("{one} was there at an earlier freeze as well"),
        ),
        (several, _) => (
            None,
            format!(
                "it stopped with {}, and may have been any of them",
                several
                    .iter()
                    .map(|(name, place)| format!("{name} {place}"))
                    .collect::<Vec<_>>()
                    .join(" and ")
            ),
        ),
    };
    if there.len() > 1 {
        verdict.suspects = there.iter().map(|(name, _)| name.clone()).collect();
    }
    let behind: Vec<String> = there
        .iter()
        .filter(|(name, _)| Some(name) != playing.as_ref() && Some(name) != blamed.as_ref())
        .map(|(name, _)| name.clone())
        .collect();
    let mut words = why;
    match &blamed {
        Some(name) => {
            words.push_str(&format!(
                ", so {name} is skipped for this run, and a playlist passes its cues over"
            ));
            if playing.as_ref().is_some_and(|scene| scene != name) {
                words.push_str("; the scene that was playing goes on");
            }
            if !verdict.quarantine.contains(name) {
                verdict.quarantine.push(name.clone());
            }
        }
        None => {
            words.push_str(", so none is skipped");
            if playing.is_some() {
                words.push_str(", and the scene that was playing goes on");
            }
        }
    }
    if world.previewed().is_some() {
        words.push_str("; the preview is not opened again by itself");
    }
    if !behind.is_empty() {
        words.push_str(&format!(
            "; {} {} not prepared ahead in the background",
            behind.join(" and "),
            if behind.len() == 1 { "is" } else { "are" }
        ));
    }
    verdict.unproven = behind;
    verdict.words = words;
    verdict
}

/// The fact called `wanted`; an empty one is none.
fn fact(facts: &[(String, String)], wanted: &str) -> Option<String> {
    facts
        .iter()
        .find(|(key, _)| key == wanted)
        .map(|(_, value)| value.clone())
        .filter(|value| !value.is_empty())
}

/// The restart sequence for a loop frozen for `stalled`: confirm, decide,
/// report, replace, end. Called from the watchdog thread only.
pub fn on_stall(world: &dyn World, stalled: Duration) -> Outcome {
    let facts = Facts {
        reset_confirmed: world.reset_logged(stalled + EVENT_MARGIN) || world.reset_standing(),
        restarts: world.restarts(),
        under_launcher: world.under_launcher(),
    };
    match decide(facts) {
        Action::Stay(reason) => {
            if facts.reset_confirmed || world.stuck_in_swap() {
                world.tell_operator(&format!(
                    "The output has been frozen for {} s: {reason}.\n\nClose Strobe from the Task \
                     Manager and start it again; the show resumes where it was.",
                    stalled.as_secs()
                ));
            }
            failure::report(
                failure::Failure::new(failure::Subsystem::Context, "frame loop frozen")
                    .message(format!(
                        "the show has been frozen for {} s: {reason}",
                        stalled.as_secs()
                    ))
                    .action(
                        "close Strobe from the Task Manager and start it again; the show \
                         resumes where it was",
                    ),
            );
            Outcome::Stayed(reason)
        }
        Action::ExitForLauncher => {
            let mut verdict = judge(world);
            world.leave_for_launcher(&verdict);
            if !verdict.quarantine.is_empty() {
                // It is told of no earlier freeze, and a playlist's cues are
                // not passed over.
                verdict.words = "the scene that was playing, or was made ready alone, is not \
                                 opened again; a playlist goes on from its last position"
                    .to_string();
            }
            report_restart(world, &verdict, stalled, "the launcher will start it again");
            end(world);
            Outcome::ExitedForLauncher
        }
        Action::Relaunch => {
            let number = facts.restarts + 1;
            let verdict = judge(world);
            if let Err(error) = world.start_replacement(number, &verdict) {
                let reason = format!("a replacement could not be started: {error}");
                failure::report(
                    failure::Failure::new(failure::Subsystem::Context, "frame loop frozen")
                        .message(format!(
                            "the graphics driver reset and the show is frozen, and {reason}"
                        ))
                        .action("close Strobe from the Task Manager and start it again"),
                );
                world.tell_operator(&format!(
                    "The graphics driver reset, the show is frozen, and {reason}.\n\nClose Strobe \
                     from the Task Manager and start it again."
                ));
                return Outcome::ReplacementFailed(reason);
            }
            report_restart(world, &verdict, stalled, "a new Strobe is starting");
            end(world);
            Outcome::Relaunched
        }
    }
}

/// A lost graphics context that this process could not bring back (D1170):
/// the same decision as for a frozen loop, for a process that is about to end
/// by itself. A replacement waits for that. Called once the event loop has
/// ended, before `main` returns.
pub fn after_failed_recovery(world: &dyn World) -> Outcome {
    let facts = Facts {
        reset_confirmed: true,
        restarts: world.restarts(),
        under_launcher: world.under_launcher(),
    };
    match decide(facts) {
        // Said by `main` in its box, with why the recovery failed.
        Action::Stay(_) => Outcome::Stayed(format!(
            "Strobe was already restarted {} times and lost the graphics context again, so it \
             will not restart again. Start it by hand, and restart Windows if that fails too",
            facts.restarts
        )),
        // The launcher restarts it after any exit (D450).
        Action::ExitForLauncher => Outcome::ExitedForLauncher,
        Action::Relaunch => {
            let number = facts.restarts + 1;
            let verdict = judge(world);
            if let Err(error) = world.start_replacement(number, &verdict) {
                return Outcome::ReplacementFailed(format!(
                    "a replacement could not be started: {error}"
                ));
            }
            failure::report(
                failure::Failure::new(failure::Subsystem::Context, "recover")
                    .message(format!(
                        "the graphics context was lost and could not be brought back in this \
                         process. Restart {number} of {MAX_RESTARTS}"
                    ))
                    .action(format!("a new Strobe is starting; {}", verdict.words)),
            );
            Outcome::Relaunched
        }
    }
}

fn report_restart(world: &dyn World, verdict: &Verdict, stalled: Duration, next: &str) {
    let restarts = world.restarts();
    failure::report(
        failure::Failure::new(failure::Subsystem::Context, "frame loop frozen")
            .message(format!(
                "the graphics driver reset and froze this Strobe for {} s: \
                 its graphics call never returned, and this driver does not report a reset to \
                 the app. Restart {} of {MAX_RESTARTS}",
                stalled.as_secs(),
                restarts + 1
            ))
            .action(format!(
                "Strobe is ending itself and {next}; {}. Forcing --gl angle-d3d11 recovers a \
                 reset without a restart",
                verdict.words
            )),
    );
}

fn end(world: &dyn World) {
    world.say_goodbye();
    logger::flush(Duration::from_millis(500));
    world.end_process();
}

/// The real world.
#[derive(Debug, Clone, Copy, Default)]
pub struct System;

impl World for System {
    fn reset_logged(&self, within: Duration) -> bool {
        // Frozen while it rebuilds a lost context: the loss is what the app
        // is recovering from, and some drivers' resets are never logged
        // (the T480's, D1170).
        ASSUMED.load(Ordering::SeqCst)
            || crate::stall::current_phase() == crate::stall::Phase::Recovery
            || event_logged(within)
    }

    fn stuck_in_swap(&self) -> bool {
        crate::stall::current_phase() == crate::stall::Phase::Swap
    }

    fn tell_operator(&self, text: &str) {
        let notice = crate::notify::CrashNotice {
            kind: crate::notify::CrashKind::Frozen,
            summary: text.to_string(),
            report: None,
            dump: None,
        };
        // The box waits for a click; the watchdog does not.
        let shown = std::thread::Builder::new()
            .name("strobe-frozen-notice".to_string())
            .spawn(move || crate::notify::notify(&notice));
        if let Err(error) = shown {
            log::error!("the frozen show could not be said in a box: {error}");
        }
    }

    fn restarts(&self) -> u32 {
        restarts()
    }

    fn reset_standing(&self) -> bool {
        restarts() > 0
            && std::env::var(PREV_RESET_ENV).is_ok_and(|value| value == "1")
            && uptime() <= STANDING_WINDOW
    }

    fn scene(&self) -> Option<String> {
        fact(&crate::context::try_snapshot()?, crate::context::SCENE)
    }

    fn preparing(&self) -> Vec<String> {
        let facts = crate::context::try_snapshot().unwrap_or_default();
        let too = fact(&facts, crate::context::PREPARING_TOO).unwrap_or_default();
        fact(&facts, crate::context::PREPARING)
            .into_iter()
            .chain(too.lines().map(str::to_string))
            .collect()
    }

    fn previewed(&self) -> Option<String> {
        fact(&crate::context::try_snapshot()?, crate::context::PREVIEWED)
    }

    fn suspects(&self) -> Vec<String> {
        listed(SUSPECTS_ENV)
    }

    fn quarantined(&self) -> Vec<String> {
        quarantined()
    }

    fn under_launcher(&self) -> bool {
        std::env::args_os().any(|arg| arg == LAUNCHER_FLAG)
    }

    fn start_replacement(&self, restarts: u32, verdict: &Verdict) -> std::io::Result<()> {
        let facts = crate::context::try_snapshot().unwrap_or_default();
        let dark = fact(&facts, crate::context::BLACKOUT).is_some();
        let exe = std::env::current_exe()?;
        let mut command = Command::new(exe);
        command
            .args(std::env::args_os().skip(1))
            .env(RESTARTS_ENV, restarts.to_string())
            .env(REPLACES_ENV, std::process::id().to_string())
            .env(PREV_RESET_ENV, "1")
            .env(QUARANTINE_ENV, write_scene_list(&verdict.quarantine))
            .env(SET_ASIDE_ENV, write_scene_list(&set_aside()))
            .env(
                UNPROVEN_ENV,
                write_scene_list(&joined(unproven(), &verdict.unproven)),
            )
            .env(
                SUSPECTS_ENV,
                write_scene_list(&joined(listed(SUSPECTS_ENV), &verdict.suspects)),
            )
            .env(TOLD_ENV, &verdict.words)
            .env(
                PLAYING_ENV,
                fact(&facts, crate::context::SCENE).unwrap_or_default(),
            )
            .env(BLACKOUT_ENV, if dark { "1" } else { "0" })
            .env(
                SET_ASIDE_PLAYING_ENV,
                write_scene_list(&set_aside_playing()),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        detach(&mut command);
        let child = command.spawn()?;
        log::warn!("replacement Strobe started (pid {})", child.id());
        Ok(())
    }

    fn leave_for_launcher(&self, verdict: &Verdict) {
        use std::io::Write as _;
        let Some(marker) = crate::context::try_snapshot()
            .and_then(|facts| fact(&facts, crate::context::RUN_MARKER))
        else {
            return;
        };
        let lines: String = verdict
            .unproven
            .iter()
            .map(|name| format!("beside={name}\n"))
            .collect();
        let added = std::fs::OpenOptions::new()
            .append(true)
            .open(&marker)
            .and_then(|mut file| file.write_all(lines.as_bytes()));
        if let Err(error) = added {
            log::warn!("run marker {marker}: {error}");
        }
    }

    fn say_goodbye(&self) {
        crash::say_goodbye();
    }

    fn end_process(&self) {
        #[cfg(windows)]
        crate::native::terminate_this_process(1);
        // Windows refused, or this is not Windows: an ordinary exit.
        std::process::exit(1);
    }
}

/// The replacement is not a child of the frozen process's console or
/// process group, so ending that one does not end it.
#[cfg(windows)]
fn detach(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    /// `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`.
    const FLAGS: u32 = 0x0000_0008 | 0x0000_0200;
    command.creation_flags(FLAGS);
}

#[cfg(not(windows))]
fn detach(_command: &mut Command) {}

/// How many replacements started before this process, from its
/// environment; 0 for a start by a person or a launcher.
pub fn restarts() -> u32 {
    std::env::var(RESTARTS_ENV)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(0)
}

/// When this process started, as far as this module knows: the first call.
static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

fn uptime() -> Duration {
    STARTED.get_or_init(std::time::Instant::now).elapsed()
}

/// `names` as a replacement's environment carries them: each ends with a
/// line break, which no scene folder can hold. They used to be joined with
/// commas, and `Red, Green` came out as two scenes that do not exist, so the
/// scene that froze the show was loaded again.
fn write_scene_list(names: &[String]) -> String {
    names.iter().map(|name| format!("{name}\n")).collect()
}

/// The scene names a list in `text` holds, empty items dropped: a line each
/// as [`write_scene_list`] writes them, or comma-separated and trimmed as a
/// person sets one by hand.
pub fn parse_scene_list(text: &str) -> Vec<String> {
    if text.contains('\n') {
        return text
            .split('\n')
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect();
    }
    text.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// The scenes in the environment's list `variable`.
fn listed(variable: &str) -> Vec<String> {
    std::env::var(variable)
        .map(|text| parse_scene_list(&text))
        .unwrap_or_default()
}

/// `scenes` and those of `more` it does not have.
fn joined(mut scenes: Vec<String>, more: &[String]) -> Vec<String> {
    for name in more {
        if !scenes.contains(name) {
            scenes.push(name.clone());
        }
    }
    scenes
}

/// Scenes this process itself blamed for a lost context while it was
/// preparing them (D1060): kept for the run, and handed to a replacement
/// with the ones an earlier process named.
static BLAMED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Blames `name` for the rest of this run: the library prerender, the
/// thumbnail pass and a playlist's precompile skip it, a playlist cue that
/// names it is passed over, and a replacement process inherits it (D1060).
/// A scene the operator loads by hand is not refused.
pub fn quarantine(name: &str) {
    let mut blamed = BLAMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !blamed.iter().any(|scene| scene == name) {
        blamed.push(name.to_string());
    }
}

/// Scenes this process set aside after a lost context while it prepared them.
static SET_ASIDE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Quarantines `name` ([`quarantine`]) because the graphics context was lost
/// while it was being prepared: it did not hang the GPU, so
/// the words about it say so ([`is_set_aside`]).
pub fn quarantine_after_lost_context(name: &str) {
    quarantine(name);
    let mut aside = SET_ASIDE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !aside.iter().any(|scene| scene == name) {
        aside.push(name.to_string());
    }
}

/// Scenes set aside after a lost context while they were playing.
static SET_ASIDE_PLAYING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// As [`quarantine_after_lost_context`], for a scene that was playing when
/// the context was lost and not being prepared: its words say so (D1125).
pub fn quarantine_while_playing(name: &str) {
    quarantine_after_lost_context(name);
    let mut aside = SET_ASIDE_PLAYING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !aside.iter().any(|scene| scene == name) {
        aside.push(name.to_string());
    }
}

/// The set-aside scenes that were playing, from this process and from the
/// ones before it.
pub fn set_aside_playing() -> Vec<String> {
    let mut scenes: Vec<String> = std::env::var(SET_ASIDE_PLAYING_ENV)
        .map(|text| parse_scene_list(&text))
        .unwrap_or_default();
    let aside = SET_ASIDE_PLAYING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for scene in aside.iter() {
        if !scenes.contains(scene) {
            scenes.push(scene.clone());
        }
    }
    scenes
}

/// Whether `name` was set aside after the context was lost while it was
/// playing ([`quarantine_while_playing`]).
pub fn is_set_aside_while_playing(name: &str) -> bool {
    is_set_aside(name) && set_aside_playing().iter().any(|scene| scene == name)
}

/// The quarantined scenes that were set aside after a lost context, from
/// this process and from the ones before it.
pub fn set_aside() -> Vec<String> {
    let mut scenes: Vec<String> = std::env::var(SET_ASIDE_ENV)
        .map(|text| parse_scene_list(&text))
        .unwrap_or_default();
    let aside = SET_ASIDE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for scene in aside.iter() {
        if !scenes.contains(scene) {
            scenes.push(scene.clone());
        }
    }
    scenes
}

/// Whether `name` is quarantined after a lost context and not for a hang:
/// "hung the GPU" is true only of a quarantined scene this is not.
pub fn is_set_aside(name: &str) -> bool {
    is_quarantined(name) && set_aside().iter().any(|scene| scene == name)
}

/// The scenes this process must not prepare or put in a show: those an
/// earlier process of its restart chain froze on (D983), then those this
/// one blamed ([`quarantine`]). Empty for an ordinary start.
pub fn quarantined() -> Vec<String> {
    let mut scenes: Vec<String> = std::env::var(QUARANTINE_ENV)
        .map(|text| parse_scene_list(&text))
        .unwrap_or_default();
    let blamed = BLAMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for scene in blamed.iter() {
        if !scenes.contains(scene) {
            scenes.push(scene.clone());
        }
    }
    scenes
}

/// Whether the scene called `name` is quarantined.
pub fn is_quarantined(name: &str) -> bool {
    quarantined().iter().any(|scene| scene == name)
}

/// Scenes blamed once, by an unknown reset, while being prepared (D1061).
static DEFERRED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Notes that a context was lost once while `name` was being prepared and
/// nothing proves it guilty: background preparation (the prerender, the
/// thumbnail pass) leaves it alone for the run and a playlist's precompile
/// does it last, but a cue that names it still plays and a hand load works.
/// A second loss is [`quarantine`]. Also used for a scene whose compile the
/// driver never finished (D1164).
pub fn defer_preparing(name: &str) {
    let mut deferred = DEFERRED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !deferred.iter().any(|scene| scene == name) {
        deferred.push(name.to_string());
    }
}

/// Whether `name` was blamed once while being prepared ([`defer_preparing`]),
/// or may have caused a freeze ([`is_unproven`]).
pub fn is_deferred_preparing(name: &str) -> bool {
    is_unproven(name)
        || DEFERRED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|scene| scene == name)
}

/// Scenes the run before this one left behind ([`note_unproven`]).
static UNPROVEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Notes that `name` was in the preview when the run before this one died, for
/// a start that no [`UNPROVEN_ENV`] tells: a launcher's.
pub fn note_unproven(name: &str) {
    let mut scenes = UNPROVEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !scenes.iter().any(|scene| scene == name) {
        scenes.push(name.to_string());
    }
}

/// The scenes that were behind the one playing when an earlier Strobe froze.
pub fn unproven() -> Vec<String> {
    let here = UNPROVEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    joined(listed(UNPROVEN_ENV), &here)
}

/// Whether `name` was in the preview or being prepared when an earlier Strobe
/// froze with another one playing (D1182, D1210). It may have caused it and
/// nothing proves it, so background preparation leaves it alone and a playlist
/// prepares it last, but a cue still plays it, and a person may load or
/// preview it.
pub fn is_unproven(name: &str) -> bool {
    unproven().iter().any(|scene| scene == name)
}

/// What the freeze this process follows came to, in its report's words.
pub fn told() -> Option<String> {
    std::env::var(TOLD_ENV)
        .ok()
        .filter(|words| restarts() > 0 && !words.is_empty())
}

/// The scene that was playing when the Strobe this one replaces froze, blamed
/// or not.
pub fn was_playing() -> Option<String> {
    std::env::var(PLAYING_ENV)
        .ok()
        .filter(|name| restarts() > 0 && !name.is_empty())
}

/// Whether the output was blacked out when the Strobe this one replaces froze;
/// `None` for an ordinary start.
pub fn was_dark() -> Option<bool> {
    std::env::var(BLACKOUT_ENV)
        .ok()
        .filter(|_| restarts() > 0)
        .map(|value| value == "1")
}

/// Scenes left out for this run (D1113).
static LEFT_OUT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Leaves `name` out for the rest of this run: it was the scene in
/// preparation at the second lost context, whatever the driver said. Nothing
/// blames it: it is neither [`quarantine`]d nor passed to a replacement
/// process, and nothing is saved, so the next run tries it again. A playlist
/// passes over its cues, and no background job prepares it; a scene
/// somebody asks for by hand may still be loaded.
pub fn leave_out(name: &str) {
    let mut left = LEFT_OUT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !left.iter().any(|scene| scene == name) {
        left.push(name.to_string());
    }
}

/// Whether `name` is left out for this run ([`leave_out`]).
pub fn is_left_out(name: &str) -> bool {
    LEFT_OUT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .any(|scene| scene == name)
}

/// Whether background preparation leaves `name` alone: quarantined, blamed
/// once while being prepared, or left out for the run.
pub fn skipped_when_preparing(name: &str) -> bool {
    is_quarantined(name) || is_deferred_preparing(name) || is_left_out(name)
}

/// For a replacement: waits until the process it replaces has ended, so the
/// two never hold the windows and the network ports together, and says in
/// the log that this start follows a driver reset. Call early in `main`,
/// before any window or socket. Does nothing for an ordinary start.
pub fn wait_for_predecessor() {
    // Starts the uptime clock the standing-reset window counts from.
    let _ = uptime();
    let Some(pid) = std::env::var(REPLACES_ENV)
        .ok()
        .and_then(|text| text.parse::<u32>().ok())
    else {
        return;
    };
    let gone = wait_for_exit(pid, PREDECESSOR_WAIT);
    log::warn!(
        "restart {} after a driver reset froze the previous Strobe (pid {pid}); it {}",
        restarts(),
        if gone {
            "has ended"
        } else {
            "had not ended after the wait; carrying on"
        }
    );
}

#[cfg(windows)]
fn wait_for_exit(pid: u32, wait: Duration) -> bool {
    let milliseconds = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX);
    crate::native::ProcessWait::open(pid).is_none_or(|process| process.wait(milliseconds))
}

#[cfg(not(windows))]
fn wait_for_exit(_pid: u32, _wait: Duration) -> bool {
    true
}

/// Whether the System log has a display driver timeout (event 4101) newer
/// than `within`. Asks `wevtutil`, which a standard user may run; any
/// failure to ask, a hang included (this is the watchdog's own thread), is
/// "no", so a machine that cannot answer is never
/// restarted on a guess.
#[cfg(windows)]
fn event_logged(within: Duration) -> bool {
    const LIMIT: Duration = Duration::from_secs(10);
    let query = event_query(within);
    let mut command = Command::new("wevtutil");
    command.args(["qe", "System", &format!("/q:{query}"), "/c:1", "/f:text"]);
    crate::system::output_within(command, LIMIT).is_some()
}

#[cfg(not(windows))]
fn event_logged(_within: Duration) -> bool {
    false
}

/// The XPath filter for display driver timeouts newer than `within`.
#[cfg_attr(
    all(not(windows), not(test)),
    expect(dead_code, reason = "only Windows has the log")
)]
fn event_query(within: Duration) -> String {
    format!(
        "*[System[(EventID=4101) and TimeCreated[timediff(@SystemTime) <= {}]]]",
        within.as_millis()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use std::cell::RefCell;

    fn there(playing: &str, previewed: &str, preparing: &str) -> Fake {
        let some = |name: &str| Some(name.to_string()).filter(|name| !name.is_empty());
        Fake {
            reset: true,
            scene: some(playing),
            previewed: some(previewed),
            preparing: some(preparing).into_iter().collect(),
            ..Fake::default()
        }
    }

    #[test]
    fn one_scene_alone_at_a_freeze_is_skipped_and_the_words_say_so() -> Result<()> {
        for (fake, place) in [
            (there("one", "", ""), "on the output"),
            (there("", "one", ""), "in the preview"),
            (there("", "", "one"), "being prepared"),
        ] {
            let verdict = judge(&fake);
            assert_eq!(verdict.quarantine, ["one"], "{place}: nothing else was up");
            assert!(
                verdict.words.contains(&format!("one was {place}, alone"))
                    && verdict.words.contains("one is skipped"),
                "said: {}",
                verdict.words
            );
            assert!(verdict.suspects.is_empty(), "it is settled");
        }
        let nobody = judge(&there("", "", ""));
        assert!(
            nobody.quarantine.is_empty() && nobody.words.contains("none is skipped"),
            "nothing was up: {}",
            nobody.words
        );
        Ok(())
    }

    /// Backlog R-25: the words said "is skipped" of a scene that was not, and
    /// left out the one in the preview; and a scene being compiled for a
    /// playlist lost its cue with nothing to prove it.
    #[test]
    fn of_several_at_a_freeze_none_is_skipped_and_the_words_name_them_all() -> Result<()> {
        for fake in [
            there("trails", "hangs", "rain"),
            there("trails", "", "rain"),
            there("trails", "hangs", ""),
            there("", "hangs", "rain"),
        ] {
            let verdict = judge(&fake);
            assert!(verdict.quarantine.is_empty(), "nobody: {verdict:?}");
            for name in fake
                .scene
                .iter()
                .chain(&fake.previewed)
                .chain(&fake.preparing)
            {
                assert!(
                    verdict.words.contains(name.as_str()) && verdict.suspects.contains(name),
                    "{name} is named: {verdict:?}"
                );
            }
            assert!(
                verdict.words.contains("none is skipped")
                    && verdict.words.matches("is skipped").count() == 1,
                "said once, and of none: {}",
                verdict.words
            );
            assert_eq!(
                verdict.words.contains("the scene that was playing goes on"),
                fake.scene.is_some(),
                "what is on the output: {}",
                verdict.words
            );
            assert_eq!(
                verdict.words.contains("the preview is not opened again"),
                fake.previewed.is_some(),
                "the preview: {}",
                verdict.words
            );
            assert!(
                !verdict.unproven.contains(&"trails".to_string()),
                "the scene playing is not held back: {verdict:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_scene_there_at_two_freezes_is_the_one() -> Result<()> {
        let earlier = vec!["trails".to_string(), "hangs".to_string()];
        let mut fake = there("trails", "", "rain");
        fake.suspects.clone_from(&earlier);
        let verdict = judge(&fake);
        assert_eq!(verdict.quarantine, ["trails"], "with another beside it");
        assert!(
            verdict
                .words
                .contains("trails was there at an earlier freeze"),
            "why: {}",
            verdict.words
        );
        assert_eq!(verdict.unproven, ["rain"], "and the other is not");
        // Both were there before: that tells nothing.
        let mut fake = there("trails", "hangs", "");
        fake.suspects = earlier;
        assert!(judge(&fake).quarantine.is_empty(), "still either");
        // Two with the driver and nothing else: neither is proven.
        let mut fake = there("", "", "rain");
        fake.preparing.push("macro".to_string());
        let verdict = judge(&fake);
        assert!(verdict.quarantine.is_empty(), "either: {verdict:?}");
        assert_eq!(verdict.unproven, ["rain", "macro"], "both held back");
        // The same scene in two places is one scene.
        let same = judge(&there("trails", "", "trails"));
        assert_eq!(same.quarantine, ["trails"], "alone after all");
        Ok(())
    }

    #[test]
    fn a_freeze_with_a_preview_open_spares_the_scene_playing_and_the_next_names_it() -> Result<()> {
        let mut fake = there("trails", "hangs", "");
        assert_eq!(
            on_stall(&fake, Duration::from_secs(15)),
            Outcome::Relaunched,
            "restarted"
        );
        assert!(
            calls(&fake).contains(&"start 1 skipping []".to_string()),
            "nobody is skipped: {:?}",
            calls(&fake)
        );
        // The replacement opens no preview: a second freeze is the scene's.
        fake.previewed = None;
        fake.restarts = 1;
        on_stall(&fake, Duration::from_secs(15));
        assert!(
            calls(&fake).contains(&"start 2 skipping [trails]".to_string()),
            "the scene that played is named then: {:?}",
            calls(&fake)
        );
        Ok(())
    }

    #[test]
    fn a_scene_from_a_frozen_preview_is_prepared_last_and_not_quarantined() -> Result<()> {
        const NAME: &str = "unproven-unit-test";
        assert!(!is_unproven(NAME), "not yet");
        note_unproven(NAME);
        assert!(
            is_unproven(NAME) && skipped_when_preparing(NAME),
            "no background job draws it"
        );
        assert!(!is_quarantined(NAME), "its cue still plays");
        Ok(())
    }

    #[test]
    fn a_scene_blamed_in_this_process_is_quarantined_for_it_and_its_replacement() -> Result<()> {
        const NAME: &str = "blamed-in-process-unit-test";
        assert!(!is_quarantined(NAME), "not yet");
        quarantine(NAME);
        quarantine(NAME);
        assert!(is_quarantined(NAME), "blamed");
        assert_eq!(
            quarantined().iter().filter(|scene| *scene == NAME).count(),
            1,
            "named once, so the replacement's list has it once"
        );
        Ok(())
    }

    #[test]
    fn a_scene_quarantined_after_a_lost_context_is_not_taken_for_a_hang() -> Result<()> {
        const ASIDE: &str = "restart-unit-test-set-aside";
        const HUNG: &str = "restart-unit-test-hung";
        quarantine_after_lost_context(ASIDE);
        quarantine(HUNG);
        assert!(
            is_quarantined(ASIDE) && is_quarantined(HUNG),
            "both quarantined"
        );
        assert!(is_set_aside(ASIDE), "set aside after a lost context");
        assert!(!is_set_aside(HUNG), "a scene frozen on is a hang, not that");
        Ok(())
    }

    #[test]
    fn a_scene_set_aside_while_playing_is_told_from_one_set_aside_while_prepared() -> Result<()> {
        const PLAYED: &str = "restart-unit-test-played";
        const PREPARED: &str = "restart-unit-test-prepared";
        quarantine_while_playing(PLAYED);
        quarantine_after_lost_context(PREPARED);
        assert!(
            is_set_aside(PLAYED) && is_set_aside_while_playing(PLAYED),
            "it was playing"
        );
        assert!(
            is_set_aside(PREPARED) && !is_set_aside_while_playing(PREPARED),
            "this one was being prepared"
        );
        Ok(())
    }

    #[test]
    fn a_scene_blamed_once_is_deferred_and_not_quarantined() -> Result<()> {
        const NAME: &str = "deferred-in-process-unit-test";
        assert!(!skipped_when_preparing(NAME), "not yet");
        defer_preparing(NAME);
        assert!(is_deferred_preparing(NAME), "deferred");
        assert!(skipped_when_preparing(NAME), "so preparing leaves it alone");
        assert!(
            !is_quarantined(NAME) && !quarantined().iter().any(|s| s == NAME),
            "but a cue may still play it and a replacement may prepare it"
        );
        Ok(())
    }

    #[test]
    fn a_scene_left_out_is_skipped_but_not_quarantined_or_inherited() -> Result<()> {
        const NAME: &str = "left-out-in-process-unit-test";
        assert!(
            !is_left_out(NAME) && !skipped_when_preparing(NAME),
            "not yet"
        );
        leave_out(NAME);
        leave_out(NAME);
        assert!(is_left_out(NAME), "left out");
        assert!(skipped_when_preparing(NAME), "so preparing passes it over");
        assert!(
            !is_quarantined(NAME) && !quarantined().iter().any(|s| s == NAME),
            "it is not blamed, and a replacement process does not inherit it"
        );
        Ok(())
    }

    #[derive(Default)]
    struct Fake {
        reset: bool,
        restarts: u32,
        launcher: bool,
        fail_start: bool,
        standing: bool,
        scene: Option<String>,
        previewed: Option<String>,
        preparing: Vec<String>,
        suspects: Vec<String>,
        earlier: Vec<String>,
        in_swap: bool,
        calls: RefCell<Vec<String>>,
    }

    impl World for Fake {
        fn reset_logged(&self, within: Duration) -> bool {
            self.calls
                .borrow_mut()
                .push(format!("reset_logged {}", within.as_secs()));
            self.reset
        }
        fn restarts(&self) -> u32 {
            self.restarts
        }
        fn reset_standing(&self) -> bool {
            self.standing
        }
        fn scene(&self) -> Option<String> {
            self.scene.clone()
        }
        fn previewed(&self) -> Option<String> {
            self.previewed.clone()
        }
        fn preparing(&self) -> Vec<String> {
            self.preparing.clone()
        }
        fn suspects(&self) -> Vec<String> {
            self.suspects.clone()
        }
        fn quarantined(&self) -> Vec<String> {
            self.earlier.clone()
        }
        fn under_launcher(&self) -> bool {
            self.launcher
        }
        fn start_replacement(&self, restarts: u32, verdict: &Verdict) -> std::io::Result<()> {
            self.calls.borrow_mut().push(format!(
                "start {restarts} skipping [{}]",
                verdict.quarantine.join(",")
            ));
            if self.fail_start {
                Err(std::io::Error::other("no exe"))
            } else {
                Ok(())
            }
        }
        fn say_goodbye(&self) {
            self.calls.borrow_mut().push("goodbye".to_string());
        }
        fn end_process(&self) {
            self.calls.borrow_mut().push("end".to_string());
        }
        fn stuck_in_swap(&self) -> bool {
            self.in_swap
        }
        fn tell_operator(&self, _text: &str) {
            self.calls.borrow_mut().push("tell".to_string());
        }
    }

    fn calls(fake: &Fake) -> Vec<String> {
        fake.calls.borrow().clone()
    }

    #[test]
    fn a_freeze_with_no_logged_reset_is_not_restarted() -> Result<()> {
        let fake = Fake::default();
        let outcome = on_stall(&fake, Duration::from_secs(15));
        assert!(
            matches!(outcome, Outcome::Stayed(_)),
            "nothing is ended on a guess: {outcome:?}"
        );
        assert_eq!(
            calls(&fake),
            vec!["reset_logged 25".to_string()],
            "it asked, with the stall's length and the margin, and did nothing else"
        );
        Ok(())
    }

    #[test]
    fn a_swap_stuck_for_good_is_said_in_a_box_and_a_long_compile_is_not() -> Result<()> {
        let fake = Fake {
            in_swap: true,
            ..Fake::default()
        };
        on_stall(&fake, Duration::from_secs(15));
        assert_eq!(
            calls(&fake),
            ["reset_logged 25", "tell"],
            "nothing is ended on a guess, and the operator hears of it"
        );
        let fake = Fake::default();
        on_stall(&fake, Duration::from_secs(15));
        assert_eq!(
            calls(&fake),
            ["reset_logged 25"],
            "a compile may still finish"
        );
        Ok(())
    }

    #[test]
    fn a_failed_recovery_starts_a_replacement_and_ends_nothing_itself() -> Result<()> {
        let fake = Fake {
            scene: Some("cathedral".to_string()),
            ..Fake::default()
        };
        assert_eq!(
            after_failed_recovery(&fake),
            Outcome::Relaunched,
            "a new process gets a new context"
        );
        assert_eq!(
            calls(&fake),
            ["start 1 skipping [cathedral]"],
            "main ends this one"
        );
        let fake = Fake {
            restarts: MAX_RESTARTS,
            ..Fake::default()
        };
        assert!(
            matches!(after_failed_recovery(&fake), Outcome::Stayed(why) if why.contains("3 times")),
            "the limit is the watchdog's"
        );
        assert!(calls(&fake).is_empty(), "and nothing is started");
        let fake = Fake {
            launcher: true,
            ..Fake::default()
        };
        assert_eq!(
            after_failed_recovery(&fake),
            Outcome::ExitedForLauncher,
            "the launcher starts it"
        );
        assert!(calls(&fake).is_empty(), "so two never start");
        Ok(())
    }

    #[test]
    fn a_logged_reset_starts_a_replacement_then_says_goodbye_then_ends() -> Result<()> {
        let fake = Fake {
            reset: true,
            ..Fake::default()
        };
        let outcome = on_stall(&fake, Duration::from_secs(15));
        assert_eq!(outcome, Outcome::Relaunched, "relaunched");
        assert_eq!(
            calls(&fake),
            vec!["reset_logged 25", "start 1 skipping []", "goodbye", "end"],
            "the replacement exists before this process goes, and the monitor is told"
        );
        Ok(())
    }

    #[test]
    fn the_replacements_carry_the_count_and_stop_at_the_limit() -> Result<()> {
        let second = Fake {
            reset: true,
            restarts: 1,
            ..Fake::default()
        };
        on_stall(&second, Duration::from_secs(15));
        assert!(
            calls(&second)
                .iter()
                .any(|call| call.starts_with("start 2")),
            "the second restart is number 2: {:?}",
            calls(&second)
        );
        let last = Fake {
            reset: true,
            restarts: MAX_RESTARTS,
            ..Fake::default()
        };
        let outcome = on_stall(&last, Duration::from_secs(15));
        let Outcome::Stayed(reason) = outcome else {
            anyhow::bail!("past the limit nothing is restarted: {outcome:?}");
        };
        assert!(
            reason.contains("will not restart again"),
            "says plainly it cannot: {reason}"
        );
        assert!(
            !calls(&last).iter().any(|call| call == "end"),
            "the frozen process is left, with its report: {:?}",
            calls(&last)
        );
        Ok(())
    }

    #[test]
    fn under_a_launcher_the_process_only_ends() -> Result<()> {
        let fake = Fake {
            reset: true,
            launcher: true,
            ..Fake::default()
        };
        let outcome = on_stall(&fake, Duration::from_secs(15));
        assert_eq!(outcome, Outcome::ExitedForLauncher, "left to the launcher");
        assert_eq!(
            calls(&fake),
            vec!["reset_logged 25", "goodbye", "end"],
            "no second copy is started beside the launcher's"
        );
        Ok(())
    }

    #[test]
    fn a_replacement_that_cannot_start_leaves_the_show_alone() -> Result<()> {
        let fake = Fake {
            reset: true,
            fail_start: true,
            ..Fake::default()
        };
        let outcome = on_stall(&fake, Duration::from_secs(15));
        assert!(
            matches!(outcome, Outcome::ReplacementFailed(_)),
            "reported, not ended: {outcome:?}"
        );
        assert!(
            !calls(&fake).iter().any(|call| call == "end"),
            "a process that cannot be replaced is not ended: {:?}",
            calls(&fake)
        );
        Ok(())
    }

    #[test]
    fn the_scene_that_was_playing_is_handed_to_the_replacement() -> Result<()> {
        let fake = Fake {
            reset: true,
            scene: Some("tdr_long".to_string()),
            ..Fake::default()
        };
        on_stall(&fake, Duration::from_secs(15));
        assert!(
            calls(&fake).contains(&"start 1 skipping [tdr_long]".to_string()),
            "quarantined for the replacement: {:?}",
            calls(&fake)
        );
        let again = Fake {
            reset: true,
            restarts: 1,
            scene: Some("01-aurora-gradient".to_string()),
            earlier: vec!["tdr_long".to_string()],
            ..Fake::default()
        };
        on_stall(&again, Duration::from_secs(15));
        assert!(
            calls(&again).contains(&"start 2 skipping [tdr_long,01-aurora-gradient]".to_string()),
            "earlier scenes stay quarantined and the new one joins: {:?}",
            calls(&again)
        );
        let same = Fake {
            reset: true,
            restarts: 1,
            scene: Some("tdr_long".to_string()),
            earlier: vec!["tdr_long".to_string()],
            ..Fake::default()
        };
        on_stall(&same, Duration::from_secs(15));
        assert!(
            calls(&same).contains(&"start 2 skipping [tdr_long]".to_string()),
            "no duplicates: {:?}",
            calls(&same)
        );
        Ok(())
    }

    #[test]
    fn a_replacement_that_freezes_soon_stands_on_the_earlier_reset() -> Result<()> {
        let soon = Fake {
            reset: false,
            standing: true,
            restarts: 1,
            ..Fake::default()
        };
        assert_eq!(
            on_stall(&soon, Duration::from_secs(15)),
            Outcome::Relaunched,
            "restarted again with no new event"
        );
        let limit = Fake {
            standing: true,
            restarts: MAX_RESTARTS,
            ..Fake::default()
        };
        assert!(
            matches!(
                on_stall(&limit, Duration::from_secs(15)),
                Outcome::Stayed(_)
            ),
            "the limit of three still holds"
        );
        let late = Fake {
            standing: false,
            restarts: 1,
            ..Fake::default()
        };
        assert!(
            matches!(on_stall(&late, Duration::from_secs(15)), Outcome::Stayed(_)),
            "a freeze long after the start needs a reset of its own"
        );
        Ok(())
    }

    #[test]
    fn the_scene_list_is_trimmed_and_drops_empty_items() -> Result<()> {
        assert_eq!(
            parse_scene_list(" tdr_long, ,01-aurora-gradient,"),
            vec!["tdr_long".to_string(), "01-aurora-gradient".to_string()],
            "two names"
        );
        assert!(parse_scene_list("").is_empty(), "none");
        Ok(())
    }

    #[test]
    fn a_scene_with_a_comma_in_its_name_reaches_the_replacement_whole() -> Result<()> {
        for names in [
            vec!["Red, Green".to_string()],
            vec!["Red, Green".to_string(), "01-aurora".to_string()],
            Vec::new(),
        ] {
            assert_eq!(
                parse_scene_list(&write_scene_list(&names)),
                names,
                "what one process hands on is what the next one reads"
            );
        }
        Ok(())
    }

    #[test]
    fn the_event_filter_names_the_event_and_the_age() -> Result<()> {
        let query = event_query(Duration::from_secs(25));
        assert!(query.contains("EventID=4101"), "the TDR event: {query}");
        assert!(query.contains("<= 25000"), "in milliseconds: {query}");
        Ok(())
    }

    #[test]
    fn the_restart_count_is_zero_for_an_ordinary_start() -> Result<()> {
        // The variable is only ever set on a replacement's environment.
        assert_eq!(
            restarts(),
            std::env::var(RESTARTS_ENV)
                .ok()
                .and_then(|t| t.parse().ok())
                .unwrap_or(0),
            "read from the environment"
        );
        Ok(())
    }
}

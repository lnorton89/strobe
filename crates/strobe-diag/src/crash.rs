// ============================================================================
// Module:       strobe_diag::crash
// Description:  Out-of-process native crash capture: a monitor process that
//               writes the minidump and companion report when the app
//               faults inside a driver, overflows its stack, or aborts.
//
// Dependencies: crash-handler, minidumper; strobe_diag::{native, report,
//               context, logger, failure, notify, panic_hook, paths}
// ============================================================================

//! Native crash capture.
//!
//! A panic is easy: the panic hook runs in a healthy process. The failures
//! that kill a VJ show are not panics. They are access violations inside a
//! GPU driver, stack overflows, and `abort()` from a C++ runtime, and the
//! process that suffers them cannot be trusted to write its own report.
//! So the work is split across two processes:
//!
//! ```text
//!   app process                              monitor process
//!   -----------                              ---------------
//!   start_monitor() ── spawns exe ─────────▶ run_monitor_if_requested()
//!   attach CrashHandler                       minidumper Server on a local socket
//!   connect twice: dump + notes
//!   (signal handler / exception filter)
//!        │  crash!
//!        ├─ request_dump (dump link) ──────▶ reads the app's memory,
//!        │                                    writes crash-*.dmp
//!        │  (waits for the ack) ◀── ack ────  drops the dump link
//!        ├─ crash info, context, failures,
//!        │  log, panic report, end ────────▶ keeps reading the notes link
//!   dies                                     until "end", the app's death
//!                                            or a deadline; then writes
//!                                            crash-*.txt and runs the
//!                                            notifier (message box)
//! ```
//!
//! **The dump comes first (R-04).** The crashed process may have faulted
//! inside the allocator with its lock held, so anything it does after the
//! fault may stall; the dump is what must not be lost. The crash path asks
//! for it before anything else, then sends what the report needs. It never
//! allocates: every message is formatted into one buffer reserved when
//! capture is armed, read from the registries with `try_lock` only. It
//! never waits without a bound: the old `ping` before the dump is gone, the
//! log flush polls until its timeout, and the one remaining wait is the
//! dump's own acknowledgement, which the monitor sends or its death breaks.
//!
//! `minidumper`'s server stops reading a connection once it has answered a
//! dump request on it, so the notes travel on a second connection that it
//! keeps reading. The monitor's handler does not stop the server after the
//! dump; it stops it when the notes end, when the app disconnects, or
//! [`NOTES_PATIENCE`] after the dump, whichever comes first.
//!
//! The crashed app sits inside its crash handler until the monitor
//! acknowledges the dump, and `minidumper` sends that ack only after its
//! `on_minidump_created` callback returns. The report and the notice are
//! therefore left until the server loop has returned: a message box that
//! waits for a click must never keep a hung, frozen app on the projector,
//! or stop a launcher from seeing it exit.
//!
//! The monitor is the same executable started as
//! `strobe.exe --strobe-crash-monitor <socket>`. It never opens a window or
//! a GL context. It exits when the app disconnects (normal shutdown or
//! death), or after sixty seconds if the app never connected.
//!
//! ## What the app must do
//!
//! 1. First thing in `main()`, after only [`notify::set_notifier`] (the
//!    monitor reports with it):
//!    `if run_monitor_if_requested(std::env::args_os()) { return; }`
//! 2. On the **main thread**, call [`start_monitor`] and keep the returned
//!    handle alive until exit. Attaching on the main thread is what gives
//!    the main thread a stack-overflow-safe signal stack.
//!
//! [`start_monitor`] never blocks startup and never fails the app: if the
//! monitor cannot be spawned the app logs a warning and runs without
//! native capture. The connection to the monitor is made on a background
//! thread; a crash in the first moments, before it connects, is not
//! captured. `STROBE_NO_CRASH_MONITOR=1` turns the whole mechanism off,
//! which is what to do under a debugger.
//!
//! A monitor that dies mid-show (killed by antivirus, the task manager, an
//! out-of-memory killer) would leave capture silently off. A thread started
//! by [`start_monitor`] asks the monitor's process every thirty seconds
//! whether it has exited, and reports it once through
//! [`failure::report`] (D398). Capture comes back by
//! restarting the app; the monitor is not respawned.
//!
//! ## Platform notes
//!
//! The socket is a Linux abstract-namespace socket, or elsewhere a
//! Unix-domain socket file in [`paths::sockets_dir`] (the temp directory
//! when that path is too long for a socket name). On Windows that needs Windows 10
//! version 1803 or later. `std::process::abort()` on Windows compiles to a
//! fast-fail that bypasses exception filters, so an abort there leaves no
//! minidump; a *panic* still leaves its text report, which is written
//! before the abort.

use crate::failure::{Failure, Subsystem};
use crate::fixed::Fixed;
use crate::notify::{self, CrashKind, CrashNotice};
use crate::report::{self, CrashReport};
use crate::{context, failure, logger, native, panic_hook, paths, unexplained};
use crash_handler::{CrashContext, CrashEventResult, CrashHandler};
use minidumper::{Client, LoopAction, MinidumpBinary, Server, ServerHandler, SocketName};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// The hidden argument that makes the executable run as the monitor. It is
/// followed by the socket name.
pub const MONITOR_ARG: &str = "--strobe-crash-monitor";

/// Follows the socket name when the app was marked unattended
/// ([`notify::set_unattended`]), so the monitor raises no notice either.
const UNATTENDED_ARG: &str = "--strobe-unattended";

/// `STROBE_NO_CRASH_MONITOR=1` disables native crash capture.
pub const DISABLE_ENV: &str = "STROBE_NO_CRASH_MONITOR";

/// How long the app keeps trying to reach a freshly spawned monitor.
const CONNECT_BUDGET: Duration = Duration::from_secs(10);

/// Pause between connection attempts.
const CONNECT_RETRY: Duration = Duration::from_millis(25);

/// How long a refused connection is taken for a monitor still starting and
/// left out of the log. The T480 connects in about 30 ms; a slow disk or an
/// antivirus scan of the new process can take several times that.
const CONNECT_QUIET: Duration = Duration::from_millis(500);

/// How long a monitor waits for its app before giving up and exiting.
const MONITOR_PATIENCE: Duration = Duration::from_secs(60);

/// How often the app checks that its monitor process is still alive.
const WATCH_INTERVAL: Duration = Duration::from_secs(30);

/// Structured failures sent with a crash.
const FAILURE_TAIL: usize = 20;

/// Separates failure blocks on the wire; they contain newlines themselves.
const FAILURE_SEPARATOR: char = '\u{1e}';

/// Message kinds on the minidumper channel (user kinds start at 0).
/// The most bytes one crash message carries. `minidumper` asks for
/// messages well under 64 KiB: on Linux a bigger one fails outright, and
/// on Windows' stream socket the server reads it in one call.
const MESSAGE_CAP: usize = 32 * 1024;

const KIND_CONTEXT: u32 = 1;
const KIND_FAILURES: u32 = 2;
const KIND_LOG: u32 = 3;
const KIND_PANIC_REPORT: u32 = 4;
const KIND_CRASH_INFO: u32 = 5;
/// The last note: the monitor need not wait for more.
const KIND_NOTES_END: u32 = 6;
/// The app's first message: the session log's path (empty when there is
/// none). The monitor writes an unexplained-exit report only for an app
/// that said hello (R-12).
const KIND_HELLO: u32 = 7;
/// The app's last message of a clean shutdown (R-12): a link that closes
/// without it is an exit nobody explained.
const KIND_GOODBYE: u32 = 8;
/// Sent on a connection of its own before a dump request: the dump is of a
/// live, frozen process, not of a crash, so the monitor names it `stall-*`,
/// writes a stall report and keeps running (R-13). The text is the headline.
const KIND_STALL: u32 = 9;

/// How long the monitor keeps reading the notes after the dump. The crash
/// path sends them at once, so this is for a crashed process that stalls
/// part-way: the report is written with what arrived.
const NOTES_PATIENCE: Duration = Duration::from_secs(5);

// ----------------------------------------------------------------- the wire

/// The context note's `key=value` lines ([`context::try_write_pairs`]
/// writes them, each value on one line).
fn decode_pairs(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

/// What the monitor has been told by the app so far.
#[derive(Debug, Default)]
struct Received {
    context: Vec<(String, String)>,
    failures: Vec<String>,
    log: Vec<String>,
    panic_report: Option<PathBuf>,
    info: Option<String>,
    /// The session log, from the app's hello.
    log_path: Option<PathBuf>,
    /// Whether the app said goodbye.
    goodbye: bool,
}

impl Received {
    fn apply(&mut self, kind: u32, buffer: &[u8]) {
        let text = String::from_utf8_lossy(buffer);
        match kind {
            KIND_CONTEXT => self.context = decode_pairs(&text),
            KIND_FAILURES => {
                self.failures = text
                    .split(FAILURE_SEPARATOR)
                    .filter(|block| !block.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            KIND_LOG => self.log = text.lines().map(str::to_string).collect(),
            KIND_PANIC_REPORT => self.panic_report = Some(PathBuf::from(text.as_ref())),
            KIND_CRASH_INFO => self.info = Some(text.into_owned()),
            KIND_HELLO => self.log_path = Some(PathBuf::from(text.as_ref())),
            KIND_GOODBYE => self.goodbye = true,
            // KIND_NOTES_END carries nothing; the handler acts on it.
            _ => {}
        }
    }

    fn report(&self, dump: Option<&Path>, dump_error: Option<&str>) -> CrashReport {
        let mut details = Vec::new();
        match (dump, dump_error) {
            (Some(path), _) => details.push(("minidump".to_string(), file_name(path))),
            (None, Some(error)) => {
                details.push(("minidump".to_string(), format!("NOT WRITTEN: {error}")));
            }
            (None, None) => {}
        }
        if self.context.is_empty() {
            details.push((
                "note".to_string(),
                "the app could not send its session context before dying".to_string(),
            ));
        }
        CrashReport {
            kind: "native crash".to_string(),
            headline: self
                .info
                .clone()
                .unwrap_or_else(|| "native crash (details are in the minidump)".to_string()),
            details,
            context: self.context.clone(),
            failures: self.failures.clone(),
            log: self.log.clone(),
            backtrace: None,
            // The monitor is healthy and idle; it can afford the probe.
            probe_system: true,
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

// ------------------------------------------------------------- the sockets

/// The socket name the app will pass to its monitor.
fn socket_name_for_this_process() -> String {
    let pid = std::process::id();
    if cfg!(target_os = "linux") {
        return format!("strobe-crash-{pid}");
    }
    let file = format!("strobe-crash-{pid}.sock");
    let dir = paths::sockets_dir();
    // If it cannot be made, binding the socket below fails and says so.
    fs::create_dir_all(&dir).ok();
    let path = long_form(&dir).join(&file);
    let text = path.to_string_lossy().into_owned();
    // sun_path holds 108 bytes including the terminator; a deep
    // STROBE_DIAG_DIR could exceed it, so fall back to a short known path.
    if text.len() < SUN_PATH_LIMIT {
        text
    } else {
        log::info!(
            "crash monitor socket {text} is {} bytes, not under the {SUN_PATH_LIMIT} kept for AF_UNIX; using the temp directory",
            text.len()
        );
        long_form(&std::env::temp_dir())
            .join(file)
            .to_string_lossy()
            .into_owned()
    }
}

/// Bytes available in an AF_UNIX path, leaving room for the terminator.
const SUN_PATH_LIMIT: usize = 100;

/// `dir` with any 8.3 short components expanded, and without the `\\?\`
/// verbatim prefix `canonicalize` adds on Windows (AF_UNIX paths are plain
/// Win32 paths). Falls back to `dir` unchanged when it cannot be resolved.
fn long_form(dir: &Path) -> PathBuf {
    let Ok(resolved) = fs::canonicalize(dir) else {
        return dir.to_path_buf();
    };
    let text = resolved.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        Some(_) | None => resolved,
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn socket<R>(name: &str, then: impl FnOnce(SocketName<'_>) -> R) -> R {
    then(SocketName::abstract_namespace(name))
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn socket<R>(name: &str, then: impl FnOnce(SocketName<'_>) -> R) -> R {
    then(SocketName::path(name))
}

/// The monitor's side: clears a stale socket file, then binds.
///
/// Only the monitor may remove the file. This used to live in [`socket`],
/// which the app's connector also calls, so on Windows and macOS (path
/// sockets, unlike Linux's abstract namespace) every connection attempt
/// deleted the very socket the monitor was listening on, and the app never
/// connected. Found on the T480: `native capture connected: false` and no
/// minidump for an abort or a stack overflow.
fn bind_socket<R>(name: &str, then: impl FnOnce(SocketName<'_>) -> R) -> R {
    if !cfg!(any(target_os = "linux", target_os = "android")) {
        // A stale socket file from a dead process would make bind fail.
        fs::remove_file(name).ok();
    }
    socket(name, then)
}

// ------------------------------------------------------------- the monitor

/// Runs the monitor if `args` asks for it, blocking until it is done.
/// Returns `true` when this process was a monitor, in which case `main`
/// must return immediately.
///
/// Pass `std::env::args_os()`, not `std::env::args()`: this runs before the
/// panic hook exists, and `args()` panics on an argument that is not valid
/// Unicode (a Latin-1 file name on Linux), which would end the run with no
/// log and no report.
pub fn run_monitor_if_requested<I>(args: I) -> bool
where
    I: IntoIterator,
    I::Item: Into<OsString>,
{
    let mut args = args.into_iter().map(Into::into);
    while let Some(arg) = args.next() {
        if arg == MONITOR_ARG {
            match args.next().map(OsString::into_string) {
                Some(Ok(name)) => {
                    if args.next().is_some_and(|flag| flag == UNATTENDED_ARG) {
                        notify::set_unattended();
                    }
                    run_monitor(&name);
                }
                Some(Err(_)) => write_stderr("strobe crash monitor: socket name is not Unicode"),
                None => write_stderr("strobe crash monitor: missing socket name"),
            }
            return true;
        }
    }
    false
}

/// The file in the crashes folder the monitor's own trouble is appended to.
const MONITOR_LOG: &str = "monitor.log";

/// The monitor has no logger of its own (it must not rotate the app's
/// session logs away), so its own trouble goes to `crashes/monitor.log`
/// (and to its stderr, which the app nulls).
fn write_stderr(message: &str) {
    write_trouble(&paths::crashes_dir(), message);
}

/// Writes the monitor's own trouble where it can be read.
fn write_trouble(dir: &Path, message: &str) {
    // The monitor's stderr is null (it must not flash a console over the
    // show), so the file is the copy anyone will read. Best effort both.
    writeln!(std::io::stderr(), "{message}").ok();
    let written = fs::create_dir_all(dir).and_then(|()| {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(MONITOR_LOG))?;
        writeln!(file, "{} {message}", crate::clock::Utc::now().iso())
    });
    // Nowhere else to say it: the stderr copy above was the other try.
    written.ok();
}

fn run_monitor(name: &str) {
    let server = bind_socket(name, Server::with_name);
    let mut server = match server {
        Ok(server) => server,
        Err(error) => {
            write_stderr(&format!("strobe crash monitor: cannot listen: {error}"));
            return;
        }
    };
    let shutdown = Arc::new(AtomicBool::new(false));
    let connected = Arc::new(AtomicBool::new(false));
    spawn_watchdog(Arc::clone(&shutdown), Arc::clone(&connected));

    let dir = paths::crashes_dir();
    let state = Arc::new(Mutex::new(MonitorState::default()));
    let handler = MonitorHandler {
        dir: dir.clone(),
        connected,
        state: Arc::clone(&state),
        shutdown: Arc::clone(&shutdown),
        notes_patience: NOTES_PATIENCE,
    };
    if let Err(error) = server.run(Box::new(handler), &shutdown, None) {
        write_stderr(&format!("strobe crash monitor: server stopped: {error}"));
    }
    if !cfg!(target_os = "linux") {
        // Best effort: a stale socket file is removed again before the next
        // bind.
        fs::remove_file(name).ok();
    }
    // The server has acknowledged the dump by now, so the crashed app is
    // free to die while the report is written and the notice is up.
    let notice = state
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .finish(&dir);
    if let Some(notice) = notice {
        tell(notice, NOTICE_PATIENCE);
    }
}

/// How long the monitor waits for the notifier. The program it watched is
/// gone and the report is written, so nothing may keep it: a monitor that
/// waited for somebody to dismiss a box stayed for as long as nobody did,
/// holding `strobe.exe` against an update (T480, D1178).
const NOTICE_PATIENCE: Duration = Duration::from_secs(10);

/// Hands `notice` to the notifier and returns once it has it, or after
/// `patience` if it does not come back. The caller is about to end the
/// process, and the notifier's thread with it.
fn tell(notice: CrashNotice, patience: Duration) {
    let (told, done) = mpsc::channel();
    let telling = std::thread::Builder::new()
        .name("strobe-monitor-notice".to_string())
        .spawn(move || {
            notify::notify(&notice);
            // Nobody waits any more after the patience.
            told.send(()).ok();
        });
    match telling {
        Ok(_) => {
            if done.recv_timeout(patience).is_err() {
                write_stderr("strobe crash monitor: the notifier did not come back; leaving");
            }
        }
        Err(error) => write_stderr(&format!("strobe crash monitor: no notice: {error}")),
    }
}

/// Stops a monitor whose app never showed up.
fn spawn_watchdog(shutdown: Arc<AtomicBool>, connected: Arc<AtomicBool>) {
    let spawned = std::thread::Builder::new()
        .name("strobe-monitor-watchdog".to_string())
        .spawn(move || {
            std::thread::sleep(MONITOR_PATIENCE);
            if !connected.load(Ordering::SeqCst) {
                shutdown.store(true, Ordering::SeqCst);
            }
        });
    if let Err(error) = spawned {
        // The monitor still stops when the app disconnects; only an app
        // that never connects leaves it running until it is killed.
        write_stderr(&format!("strobe crash monitor: no watchdog: {error}"));
    }
}

#[derive(Debug, Default)]
struct MonitorState {
    received: Received,
    stem: Option<String>,
    /// The dump's path, or why it was not written. Kept here until the
    /// server has acknowledged the dump and let the crashed app go.
    dump: Option<Result<PathBuf, String>>,
    /// A stall dump being taken (R-13): its headline, and its stem once the
    /// dump's file is made. Kept apart from `stem` and `dump`, which belong
    /// to a crash that ends the monitor.
    stall: Option<Stall>,
}

/// A frame-loop stall's dump in progress.
#[derive(Debug)]
struct Stall {
    headline: String,
    stem: Option<String>,
}

impl MonitorState {
    /// Writes the report of a stall whose dump has been taken, or failed,
    /// and forgets the stall: the monitor carries on, the app is alive.
    fn finish_stall(&mut self, dir: &Path, dump: Result<PathBuf, String>) {
        let Some(stall) = self.stall.take() else {
            return;
        };
        let (dump, error) = match dump {
            Ok(path) => (Some(path), None),
            Err(error) => (None, Some(error)),
        };
        // What arrived with the stall is this stall's; a crash later sends
        // its own.
        let received = Received {
            context: self.received.context.clone(),
            failures: std::mem::take(&mut self.received.failures),
            log: std::mem::take(&mut self.received.log),
            info: Some(stall.headline),
            ..Received::default()
        };
        // The stall's own headline must not outlive it as the hello's note.
        self.received.info = None;
        let mut report = received.report(dump.as_deref(), error.as_deref());
        report.kind = "frame loop stall".to_string();
        report.details.push((
            "note".to_string(),
            "the process was alive and was not stopped; the dump is of the frozen process"
                .to_string(),
        ));
        report.probe_system = false;
        let stem = match stall.stem {
            Some(stem) => Ok(stem),
            None => report::claim_named(dir, "stall", ""),
        };
        let written = stem.and_then(|stem| report::write_text(dir, &stem, &report.render()));
        if let Err(error) = written {
            write_trouble(dir, &format!("strobe crash monitor: stall report: {error}"));
        }
    }

    /// The report for an exit with no goodbye and no dump (R-12), or `None`
    /// when the exit is explained, or the app never said hello.
    fn finish_unexplained(&mut self, dir: &Path) -> Option<CrashNotice> {
        let received = &self.received;
        if received.goodbye || received.panic_report.is_some() {
            return None;
        }
        let log_path = received.log_path.clone()?;
        let log_text = unexplained::read_tail(&log_path, unexplained::TAIL_BYTES);
        let report = unexplained::report(
            received.context.clone(),
            &log_path,
            log_text.as_deref(),
            panic_hook::LOG_TAIL,
            received.info.as_deref(),
        );
        let written = report::claim_named(dir, "crash", unexplained::SUFFIX)
            .and_then(|stem| report::write_text(dir, &stem, &report.render()));
        if let Err(error) = written {
            write_trouble(
                dir,
                &format!("strobe crash monitor: unexplained report: {error}"),
            );
        }
        // No notice: nobody is at the dead app's window, and an End Task
        // is not worth a message box.
        None
    }

    /// Writes the companion report (or annotates the panic report) and
    /// returns what to tell the person; `None` when there was no dump
    /// request, or when the panic hook has already told them.
    fn finish(&mut self, dir: &Path) -> Option<CrashNotice> {
        let Some(outcome) = self.dump.take() else {
            return self.finish_unexplained(dir);
        };
        let (dump, dump_error) = match outcome {
            Ok(path) => (Some(path), None),
            Err(error) => (None, Some(error)),
        };

        // An abort that followed a panic: the panic hook already wrote and
        // announced the report. Point it at the dump and stay quiet.
        if let Some(panic_report) = &self.received.panic_report {
            let line = match (&dump, &dump_error) {
                (Some(dump), _) => format!(
                    "\nMinidump of the abort that followed: {}\n",
                    file_name(dump)
                ),
                (None, Some(error)) => {
                    format!("\nMinidump of the abort that followed NOT WRITTEN: {error}\n")
                }
                (None, None) => String::new(),
            };
            append(panic_report, &line);
            return None;
        }

        let report = self.received.report(dump.as_deref(), dump_error.as_deref());
        let written = match (&self.stem, &dump) {
            (Some(stem), _) => report::write_text(dir, stem, &report.render()),
            (None, Some(dump)) => report::write_text(
                dir,
                &dump
                    .file_stem()
                    .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned()),
                &report.render(),
            ),
            (None, None) => report::claim_stem(dir)
                .and_then(|stem| report::write_text(dir, &stem, &report.render())),
        };
        let report_path = written
            .map_err(|error| write_trouble(dir, &format!("strobe crash monitor: report: {error}")))
            .ok();
        Some(CrashNotice {
            kind: CrashKind::Native,
            summary: report.headline,
            report: report_path,
            dump,
        })
    }
}

struct MonitorHandler {
    dir: PathBuf,
    connected: Arc<AtomicBool>,
    state: Arc<Mutex<MonitorState>>,
    /// Stops the server loop: set when the notes end, or by the deadline
    /// [`MonitorHandler::wait_for_notes`] starts.
    shutdown: Arc<AtomicBool>,
    /// How long the notes may take after the dump ([`NOTES_PATIENCE`]).
    notes_patience: Duration,
}

impl MonitorHandler {
    fn state(&self) -> std::sync::MutexGuard<'_, MonitorState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives the notes `notes_patience` once the dump is done (or could not
    /// be started), then stops the
    /// server with whatever arrived. A thread in the monitor, which is
    /// healthy; if it cannot be made, the notes are read until the app's
    /// connection closes, which the crashed app's death does.
    fn wait_for_notes(&self) {
        let shutdown = Arc::clone(&self.shutdown);
        let patience = self.notes_patience;
        let spawned = std::thread::Builder::new()
            .name("strobe-monitor-notes".to_string())
            .spawn(move || {
                std::thread::sleep(patience);
                shutdown.store(true, Ordering::SeqCst);
            });
        if let Err(error) = spawned {
            write_trouble(
                &self.dir,
                &format!("strobe crash monitor: no deadline for the notes: {error}"),
            );
        }
    }

    /// Claims the dump's stem (the panic report's, when one came first)
    /// and creates its file in `dir`.
    fn create_in(dir: &Path, state: &mut MonitorState) -> std::io::Result<(File, PathBuf)> {
        if let Some(stall) = state.stall.as_mut() {
            // A stall's dump has a stem of its own and is nobody's crash.
            let stem = report::claim_named(dir, "stall", "")?;
            let path = dir.join(format!("{stem}.dmp"));
            let file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?;
            stall.stem = Some(stem);
            return Ok((file, path));
        }
        let stem = match state
            .received
            .panic_report
            .as_deref()
            .and_then(Path::file_stem)
        {
            Some(stem) => stem.to_string_lossy().into_owned(),
            None => report::claim_stem(dir)?,
        };
        let path = dir.join(format!("{stem}.dmp"));
        // The stem was claimed, so no dump has this name; one that does is
        // not ours to truncate.
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        state.stem = Some(stem);
        Ok((file, path))
    }
}

/// Adds `text` to the end of the report at `path`, replacing the file
/// whole ([`report::replace`]) so a reader never sees half a line.
fn append(path: &Path, text: &str) {
    let Ok(mut bytes) = fs::read(path) else {
        return;
    };
    bytes.extend_from_slice(text.as_bytes());
    // The monitor must not fail here; the report it would have added to is
    // still whole.
    report::replace(path, &bytes).ok();
}

impl ServerHandler for MonitorHandler {
    fn create_minidump_file(&self) -> Result<(File, PathBuf), std::io::Error> {
        let mut state = self.state();
        // `minidumper` never calls `on_minidump_created` when this fails,
        // so the failure is recorded here or the crash leaves no trace.
        let created = Self::create_in(&self.dir, &mut state);
        if let Err(error) = &created {
            let message = format!(
                "the dump file could not be made in {}: {error}",
                self.dir.display()
            );
            if state.stall.is_some() {
                // Only a stall: report it and carry on.
                state.finish_stall(&self.dir, Err(message));
            } else {
                state.dump = Some(Err(message));
                // No dump follows, so the notes' deadline starts now.
                self.wait_for_notes();
            }
        }
        created
    }

    /// Records the outcome and keeps the server reading: the crashed app
    /// sends its notes after the dump (R-04). The report and the notice
    /// wait for [`run_monitor`]: `minidumper` acknowledges the dump only
    /// after this returns, and the crashed app waits for that ack.
    fn on_minidump_created(&self, result: Result<MinidumpBinary, minidumper::Error>) -> LoopAction {
        let outcome = match result {
            Ok(mut binary) => {
                // The crash path must not fail; a short dump is still read,
                // and its error is reported below.
                binary.file.flush().ok();
                Ok(binary.path)
            }
            Err(error) => Err(error.to_string()),
        };
        let mut state = self.state();
        if state.stall.is_some() {
            // A stall (R-13): the app is alive. Report it; the monitor
            // keeps its place for a crash or a goodbye.
            state.finish_stall(&self.dir, outcome);
            return LoopAction::Continue;
        }
        state.dump = Some(outcome);
        drop(state);
        // The notes follow the dump, so their deadline starts once it is
        // written: a slow dump must not use up their time (R-04).
        self.wait_for_notes();
        LoopAction::Continue
    }

    fn on_message(&self, kind: u32, buffer: Vec<u8>) {
        if kind == KIND_STALL {
            let headline = String::from_utf8_lossy(&buffer).into_owned();
            self.state().stall = Some(Stall {
                headline,
                stem: None,
            });
            return;
        }
        if kind == KIND_NOTES_END {
            // Everything the report needs has arrived; a stall's notes do
            // not end the monitor.
            if self.state().stall.is_none() {
                self.shutdown.store(true, Ordering::SeqCst);
            }
            return;
        }
        self.state().received.apply(kind, &buffer);
    }

    fn on_client_connected(&self, _num_clients: usize) -> LoopAction {
        self.connected.store(true, Ordering::SeqCst);
        LoopAction::Continue
    }

    fn on_client_disconnected(&self, num_clients: usize) -> LoopAction {
        if num_clients == 0 {
            LoopAction::Exit
        } else {
            LoopAction::Continue
        }
    }
}

// ----------------------------------------------------------------- the app

/// Keeps native crash capture alive. Drop it at the end of `main`.
pub struct MonitorHandle {
    _handler: Arc<CrashHandler>,
    child: Arc<Mutex<Child>>,
    /// Dropping this stops the watcher thread; see [`watch_monitor`].
    stop_watch: Option<Sender<()>>,
    client: Arc<OnceLock<Link>>,
}

/// The app's two connections to its monitor. `minidumper`'s server stops
/// reading a connection once it has answered a dump request on it, so the
/// notes sent after the dump need a connection of their own.
struct Link {
    /// The dump request goes here.
    dump: Client,
    /// The crash's notes go here, after the dump. `None` when the second
    /// connection could not be made: the dump is still captured.
    notes: Option<Client>,
}

/// What the crash path has, set up before any crash: the link, once the
/// connector has made it, and a buffer reserved for one message at a time,
/// so formatting the notes never asks the allocator for memory (R-04).
struct CrashPath {
    link: Arc<OnceLock<Link>>,
    buffer: Mutex<Vec<u8>>,
}

impl MonitorHandle {
    /// The monitor process's id, so a test (or a person) can tell whether it
    /// has gone once its app has.
    pub fn monitor_id(&self) -> u32 {
        self.child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .id()
    }

    /// Whether the link to the monitor is up, so a crash now would be
    /// captured. Becomes true within milliseconds of [`start_monitor`] on a
    /// healthy machine.
    pub fn is_connected(&self) -> bool {
        self.client.get().is_some()
    }

    /// Waits until [`MonitorHandle::is_connected`] or `timeout` passes.
    /// For tests and the crash demo; the app never needs to wait.
    pub fn wait_connected(&self, timeout: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < timeout {
            if self.is_connected() {
                return true;
            }
            std::thread::sleep(CONNECT_RETRY);
        }
        self.is_connected()
    }
}

impl Drop for MonitorHandle {
    /// A connected monitor exits on its own when the app disconnects. One
    /// that never got a connection would sit out its sixty-second watchdog,
    /// and anything waiting on the app's process tree (PowerShell's
    /// `Start-Process -Wait`, a CI step, a launcher) waits with it. Found on
    /// the T480: a screenshot run finished in 5.5 s and exited after 60.
    fn drop(&mut self) {
        // Before the monitor can exit: a shutdown is not a death to report.
        drop(self.stop_watch.take());
        disarm_stall_dumps();
        if let Some(link) = self.client.get() {
            // A clean exit says so (R-12): a link that closes without this
            // is reported as an exit nobody explained. Best effort: a
            // monitor that is gone has nobody to tell.
            link.dump.send_message(KIND_GOODBYE, []).ok();
        }
        if !self.is_connected() {
            let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
            // The monitor is abandoned (crash capture is off, logged above);
            // it may already have exited.
            child.kill().ok();
            // Reaps the monitor; its status is not needed.
            child.wait().ok();
        }
    }
}

/// The link, kept where [`say_goodbye`] can reach it from another thread.
static GOODBYE_SLOT: Mutex<Option<Arc<OnceLock<Link>>>> = Mutex::new(None);

fn goodbye_slot() -> std::sync::MutexGuard<'static, Option<Arc<OnceLock<Link>>>> {
    GOODBYE_SLOT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tells the monitor that this process is about to end on purpose, so the
/// link closing is not reported as an exit nobody explained (R-12). For a
/// process that ends itself without returning from `main`, as the restart
/// after a frozen driver does (R-07, D983). Best effort; `false` when there
/// is no connected monitor.
pub fn say_goodbye() -> bool {
    let link = goodbye_slot().clone();
    let Some(link) = link else {
        return false;
    };
    link.get()
        .is_some_and(|link| link.dump.send_message(KIND_GOODBYE, []).is_ok())
}

/// Starts the monitor and attaches the crash handler. Call on the main
/// thread, after [`run_monitor_if_requested`]. Returns `None` (after
/// logging why) if capture could not be set up; the app should carry on.
pub fn start_monitor() -> Option<MonitorHandle> {
    if std::env::var(DISABLE_ENV).is_ok_and(|value| value == "1") {
        log::info!("native crash capture disabled by {DISABLE_ENV}=1");
        return None;
    }
    let exe = std::env::current_exe()
        .map_err(|error| log::warn!("native crash capture off: cannot find own exe: {error}"))
        .ok()?;
    let name = socket_name_for_this_process();
    let mut child = spawn_monitor_process(&exe, &name)
        .map_err(|error| log::warn!("native crash capture off: cannot start monitor: {error}"))
        .ok()?;

    let client: Arc<OnceLock<Link>> = Arc::new(OnceLock::new());
    let path = CrashPath {
        link: Arc::clone(&client),
        buffer: Mutex::new(Vec::with_capacity(MESSAGE_CAP)),
    };
    prime(&path.buffer);
    let attached = CrashHandler::attach(native::crash_event(move |crash| on_crash(&path, crash)));
    let handler = match attached {
        Ok(handler) => handler,
        Err(error) => {
            log::warn!("native crash capture off: cannot attach handler: {error}");
            // The monitor is abandoned (crash capture is off, logged above);
            // it may already have exited.
            child.kill().ok();
            return None;
        }
    };
    set_ptracer(&handler, child.id());
    let handler = Arc::new(handler);
    arm_stall_dumps(&handler, &name);
    log::info!(
        "native crash capture armed (monitor pid {}, socket {name})",
        child.id()
    );
    spawn_connector(Arc::clone(&client), name);
    *goodbye_slot() = Some(Arc::clone(&client));
    let child = Arc::new(Mutex::new(child));
    let stop_watch = spawn_watcher(Arc::clone(&child));
    Some(MonitorHandle {
        _handler: handler,
        child,
        stop_watch,
        client,
    })
}

/// Starts the thread that notices the monitor dying. Returns the sender
/// whose drop stops it, or `None` if no thread could be made (capture still
/// works; only the notice is lost).
fn spawn_watcher(child: Arc<Mutex<Child>>) -> Option<Sender<()>> {
    let (stop, stopped) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("strobe-crash-watch".to_string())
        .spawn(move || {
            if let Some(status) = watch_monitor(&child, &stopped, WATCH_INTERVAL) {
                report_monitor_gone(&status);
            }
        });
    match spawned {
        Ok(_) => Some(stop),
        Err(error) => {
            log::warn!("crash monitor watcher not started: {error}");
            None
        }
    }
}

/// Polls the monitor process every `interval` until it has exited (returning
/// how, for the report) or `stopped` is closed or sent to (returning `None`).
///
/// The process is asked, not the socket. `minidumper`'s `Client::ping` sends a
/// ping and then blocks on a `recv` of the same socket the crash handler
/// waits on for its dump acknowledgement, so a ping in flight when the app
/// crashes could take that acknowledgement: the crashed app would then wait
/// forever on a projector, and the ping has no timeout either. `try_wait`
/// shares nothing with the crash path (D398).
fn watch_monitor(
    child: &Mutex<Child>,
    stopped: &Receiver<()>,
    interval: Duration,
) -> Option<String> {
    loop {
        match stopped.recv_timeout(interval) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return None,
        }
        let mut child = child.lock().unwrap_or_else(PoisonError::into_inner);
        // An error from the query leaves the monitor's state unknown; the
        // next poll asks again.
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status.to_string());
        }
    }
}

/// Tells the person, once, that native crash capture has stopped.
fn report_monitor_gone(status: &str) {
    failure::report(
        Failure::new(Subsystem::Diagnostics, "crash capture")
            .message(format!(
                "the crash monitor process exited while Strobe was still running ({status})"
            ))
            .action(
                "native crashes (driver faults, stack overflows) are no longer captured; \
                 panics still write a report. Restart Strobe to re-arm capture",
            ),
    );
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn set_ptracer(handler: &CrashHandler, monitor_pid: u32) {
    // Under Yama's ptrace_scope a process may only be traced by its
    // ancestors; naming the monitor makes the dump work regardless.
    handler.set_ptracer(Some(monitor_pid));
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn set_ptracer(_handler: &CrashHandler, _monitor_pid: u32) {}

fn spawn_monitor_process(exe: &Path, name: &str) -> std::io::Result<Child> {
    let mut command = Command::new(exe);
    command
        .arg(MONITOR_ARG)
        .arg(name)
        .args(notify::is_unattended().then_some(UNATTENDED_ARG))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_console(&mut command);
    command.spawn()
}

/// Starts the monitor without a console window flashing over the show.
#[cfg(windows)]
fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    /// `CREATE_NO_WINDOW`.
    const FLAGS: u32 = 0x0800_0000;
    command.creation_flags(FLAGS);
}

#[cfg(not(windows))]
fn hide_console(_command: &mut Command) {}

/// Connects to the monitor in the background so startup never waits: the
/// dump link, then the notes link ([`Link`]).
fn spawn_connector(slot: Arc<OnceLock<Link>>, name: String) {
    let spawned = std::thread::Builder::new()
        .name("strobe-crash-connect".to_string())
        .spawn(move || {
            let started = Instant::now();
            let mut last_error: Option<String> = None;
            let mut logged: Option<String> = None;
            let mut failures = 0_u32;
            while started.elapsed() < CONNECT_BUDGET {
                match socket(&name, Client::with_name) {
                    Ok(dump) => {
                        // The monitor is listening now, so the second
                        // connection is made at once or not at all. The
                        // first is never dropped for it: a monitor whose
                        // last client leaves exits.
                        let notes = socket(&name, Client::with_name)
                            .map_err(|error| {
                                log::warn!(
                                    "crash monitor notes link failed ({error}); a crash will leave a dump with no report context"
                                );
                            })
                            // Logged above; the dump link alone still works.
                            .ok();
                        say_hello(&dump);
                        // First connection wins; there is only ever one.
                        slot.set(Link { dump, notes }).ok();
                        log::info!(
                            "connected to crash monitor after {:?} ({})",
                            started.elapsed(),
                            match failures {
                                0 => "first try".to_string(),
                                n => format!("{} tries; it was still starting", n + 1),
                            }
                        );
                        return;
                    }
                    Err(error) => {
                        // A refusal in the first moments is the monitor not
                        // listening yet (about 30 ms on the T480), so it is
                        // not logged then: the log read like a failure on
                        // every run (T480 Task 50, R-09). Its text is still
                        // the only clue when every attempt fails, so past
                        // the grace each new text is logged at once, long
                        // before the budget runs out.
                        failures = failures.saturating_add(1);
                        let text = error.to_string();
                        if started.elapsed() >= CONNECT_QUIET
                            && logged.as_deref() != Some(text.as_str())
                        {
                            log::info!(
                                "crash monitor connect to {name} still failing after {:?}: {text}",
                                started.elapsed()
                            );
                            logged = Some(text.clone());
                        }
                        last_error = Some(text);
                    }
                }
                std::thread::sleep(CONNECT_RETRY);
            }
            log::warn!(
                "crash monitor never accepted a connection ({}); native capture is off",
                last_error.as_deref().unwrap_or("no error recorded")
            );
        });
    if let Err(error) = spawned {
        log::warn!("native crash capture off: connector thread failed: {error}");
    }
}

/// Runs in the compromised context. Asks the monitor for the dump first,
/// then sends the notes the report is made from (R-04): the dump is what a
/// crash inside the allocator must not cost. Allocates nothing (every note
/// is formatted into the buffer reserved at start-up), takes no lock it
/// might wait for (`try_lock` everywhere), never logs, and waits without a
/// bound only for the dump's acknowledgement, which the monitor sends or
/// its death breaks.
fn on_crash(path: &CrashPath, crash: &CrashContext) -> CrashEventResult {
    if STALL_PENDING.load(Ordering::SeqCst) {
        return stall_dump(crash);
    }
    let Some(link) = path.link.get() else {
        return CrashEventResult::Handled(false);
    };
    let dumped = link.dump.request_dump(crash).is_ok();
    if let (Some(notes), Ok(mut buffer)) = (&link.notes, path.buffer.try_lock()) {
        write_notes(
            &mut buffer,
            |kind, bytes| {
                // Inside the crash handler: each note is best effort.
                notes.send_message(kind, bytes).ok();
            },
            |out| describe(crash, out),
        );
    }
    logger::flush_for_crash(logger::CRASH_FLUSH_TIMEOUT);
    CrashEventResult::Handled(dumped)
}

/// Tells the monitor what an exit with no goodbye will be reported from
/// (R-12): the session facts as they are now, then the session log's path.
/// The path comes last and is the hello: the monitor reports an unexplained
/// exit only for an app that said it.
fn say_hello(dump: &Client) {
    let facts: String = context::snapshot()
        .iter()
        .map(|(key, value)| format!("{key}={}\n", value.replace(['\n', '\r'], " ")))
        .collect();
    // Best effort: a monitor that refuses these has no use for the app.
    dump.send_message(KIND_CONTEXT, facts).ok();
    let log = logger::log_file().map_or_else(String::new, |path| path.display().to_string());
    // Best effort, as above.
    dump.send_message(KIND_HELLO, log).ok();
}

// ------------------------------------------------------- the stall's dump

/// Set while a stall dump is being taken, so [`on_crash`] (called by the
/// simulated exception) knows it is not a crash. A bare atomic: the crash
/// path must not take a lock to ask.
static STALL_PENDING: AtomicBool = AtomicBool::new(false);

/// What a stall dump needs, kept for the life of the monitor.
#[derive(Default)]
struct StallSlot {
    /// Simulates the exception that asks for the dump. Windows only: the
    /// exception filter's simulation is the supported way to get a
    /// `CrashContext` of a process that has not crashed.
    #[cfg(windows)]
    handler: Option<Arc<CrashHandler>>,
    /// The monitor's socket, for the stall's connection of its own.
    socket: String,
    /// The report's headline for this stall.
    headline: String,
}

static STALL_SLOT: Mutex<Option<StallSlot>> = Mutex::new(None);

fn stall_slot() -> std::sync::MutexGuard<'static, Option<StallSlot>> {
    STALL_SLOT.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg_attr(
    not(windows),
    expect(unused_variables, reason = "only Windows simulates the exception")
)]
fn arm_stall_dumps(handler: &Arc<CrashHandler>, socket: &str) {
    *stall_slot() = Some(StallSlot {
        #[cfg(windows)]
        handler: Some(Arc::clone(handler)),
        socket: socket.to_string(),
        headline: String::new(),
    });
}

fn disarm_stall_dumps() {
    *stall_slot() = None;
}

/// Asks the monitor for a minidump of this live, frozen process, named
/// `stall-*.dmp`, and a `stall-*.txt` beside it (R-13). The process is not
/// stopped. Returns whether the monitor took the dump: `false` where this
/// is not supported (everywhere but Windows for now), when there is no
/// monitor, or when it failed, and the caller writes its own report.
///
/// Call it from the watchdog thread, never the frame loop.
pub fn request_stall_dump(headline: &str) -> bool {
    #[cfg(windows)]
    {
        let handler = {
            let mut slot = stall_slot();
            let Some(slot) = slot.as_mut() else {
                return false;
            };
            slot.headline = headline.to_string();
            slot.handler.clone()
        };
        let Some(handler) = handler else {
            return false;
        };
        STALL_PENDING.store(true, Ordering::SeqCst);
        let result = handler.simulate_exception(None);
        STALL_PENDING.store(false, Ordering::SeqCst);
        matches!(result, CrashEventResult::Handled(true))
    }
    #[cfg(not(windows))]
    {
        // Nothing to ask here: only Windows takes a dump of a live process.
        let _ = headline;
        false
    }
}

/// The simulated exception's callback: the stall's notes and then its dump,
/// over a connection of its own, so the crash path's two links are still
/// there for a real crash. A healthy thread, so it may allocate and wait.
fn stall_dump(crash: &CrashContext) -> CrashEventResult {
    let (socket_name, headline) = {
        let slot = stall_slot();
        match slot.as_ref() {
            Some(slot) => (slot.socket.clone(), slot.headline.clone()),
            None => return CrashEventResult::Handled(false),
        }
    };
    let Ok(client) = socket(&socket_name, Client::with_name) else {
        return CrashEventResult::Handled(false);
    };
    // Best effort, each: the dump below is what matters.
    client.send_message(KIND_STALL, headline.as_bytes()).ok();
    let mut buffer = Vec::with_capacity(MESSAGE_CAP);
    write_notes(
        &mut buffer,
        |kind, bytes| {
            if kind != KIND_NOTES_END {
                // Best effort: the dump below is what matters.
                client.send_message(kind, bytes).ok();
            }
        },
        |out| {
            use std::fmt::Write as _;
            // A full buffer cuts the headline; what fits is still sent.
            out.write_str(&headline).ok();
        },
    );
    CrashEventResult::Handled(client.request_dump(crash).is_ok())
}

/// Runs the crash path's notes once, sending nothing, when capture is
/// armed, so whatever it initialises lazily is initialised now and not
/// first in a crash. On macOS std boxes each mutex's pthread lock the first
/// time it is locked (`try_lock` too), a 64-byte allocation per mutex: the
/// buffer's, the facts', the failures', the log ring's and the panic
/// report's are all locked here (R-04, D812).
fn prime(buffer: &Mutex<Vec<u8>>) {
    let mut buffer = buffer.lock().unwrap_or_else(PoisonError::into_inner);
    write_notes(&mut buffer, |_, _| {}, |_| {});
}

/// Formats each note into `buffer` (whose capacity was reserved) and hands
/// it to `send`, then sends the end marker. Allocates nothing:
/// `crash_path_notes_do_not_allocate` measures it.
fn write_notes(
    buffer: &mut Vec<u8>,
    mut send: impl FnMut(u32, &[u8]),
    describe: impl FnOnce(&mut Fixed<'_>),
) {
    {
        let mut out = Fixed::new(buffer);
        describe(&mut out);
        send(KIND_CRASH_INFO, out.bytes());
    }
    {
        let mut out = Fixed::new(buffer);
        if context::try_write_pairs(&mut out) {
            send(KIND_CONTEXT, out.bytes());
        }
    }
    {
        let mut out = Fixed::new(buffer);
        let mut separator = [0_u8; 4];
        let separator = FAILURE_SEPARATOR.encode_utf8(&mut separator);
        if failure::try_write_recent(FAILURE_TAIL, separator, MESSAGE_CAP, &mut out) {
            send(KIND_FAILURES, out.bytes());
        }
    }
    {
        let mut out = Fixed::new(buffer);
        if logger::try_write_recent_lines(panic_hook::LOG_TAIL, MESSAGE_CAP, &mut out) {
            send(KIND_LOG, out.bytes());
        }
    }
    {
        let mut out = Fixed::new(buffer);
        if panic_hook::try_write_last_report(&mut out) {
            send(KIND_PANIC_REPORT, out.bytes());
        }
    }
    send(KIND_NOTES_END, &[]);
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn describe(crash: &CrashContext, out: &mut impl std::fmt::Write) {
    let signal = crash.siginfo.ssi_signo;
    // A full buffer cuts the text; the rest is still sent.
    write!(out, "native crash: {} ({signal})", signal_name(signal)).ok();
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn signal_name(signal: u32) -> &'static str {
    match signal {
        4 => "SIGILL, illegal instruction",
        6 => "SIGABRT, abort",
        7 => "SIGBUS, bus error",
        8 => "SIGFPE, arithmetic error",
        11 => "SIGSEGV, invalid memory access or stack overflow",
        5 => "SIGTRAP, trap",
        _ => "signal",
    }
}

#[cfg(windows)]
fn describe(crash: &CrashContext, out: &mut impl std::fmt::Write) {
    // The cast reinterprets the NTSTATUS bits for hex display. A full
    // buffer cuts the text; the rest is still sent.
    write!(
        out,
        "native crash: exception code 0x{:08X}",
        crash.exception_code as u32
    )
    .ok();
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
fn describe(_crash: &CrashContext, out: &mut impl std::fmt::Write) {
    // A full buffer cuts the text; the rest is still sent.
    out.write_str("native crash: mach exception").ok();
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    #[test]
    fn pairs_survive_the_wire_and_lose_newlines() -> Result<()> {
        context::set("test.wire.equals", "a=b");
        context::set("test.wire.note", "line one\nline two");
        let mut buffer = Vec::with_capacity(MESSAGE_CAP);
        let mut out = Fixed::new(&mut buffer);
        // Other tests share the facts lock; it frees within a few tries.
        let written = (0..10_000).any(|_| {
            std::thread::yield_now();
            context::try_write_pairs(&mut out)
        });
        let decoded = decode_pairs(&String::from_utf8_lossy(out.bytes()));
        context::remove("test.wire.equals");
        context::remove("test.wire.note");
        assert!(written, "the facts were written");
        let value = |key: &str| {
            decoded
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(
            value("test.wire.equals").as_deref(),
            Some("a=b"),
            "an = in a value"
        );
        assert_eq!(
            value("test.wire.note").as_deref(),
            Some("line one line two"),
            "a value stays on its line"
        );
        assert!(
            value("build").is_some() && value("frame").is_some(),
            "{decoded:?}"
        );
        Ok(())
    }

    #[test]
    fn received_messages_become_a_native_report() -> Result<()> {
        let mut received = Received::default();
        received.apply(KIND_CRASH_INFO, b"native crash: SIGSEGV");
        received.apply(KIND_CONTEXT, b"scene.name=cathedral\nframe=900");
        received.apply(
            KIND_FAILURES,
            format!("SHADER\nphase=link{FAILURE_SEPARATOR}AUDIO\nphase=capture").as_bytes(),
        );
        received.apply(KIND_LOG, b"line one\nline two");
        received.apply(99, b"unknown kinds are ignored");

        let dump = PathBuf::from("/crashes/crash-20261008-120000.dmp");
        let report = received.report(Some(&dump), None);
        let text = report.render();
        assert_eq!(report.failures.len(), 2, "two failure blocks");
        for needle in [
            "kind:    native crash",
            "summary: native crash: SIGSEGV",
            "minidump: crash-20261008-120000.dmp",
            "scene.name",
            "cathedral",
            "line two",
            "see the minidump",
        ] {
            assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
        }
        Ok(())
    }

    #[test]
    fn a_missing_context_and_dump_failure_are_stated() -> Result<()> {
        let report = Received::default().report(None, Some("ptrace denied"));
        let text = report.render();
        assert!(text.contains("NOT WRITTEN: ptrace denied"), "got:\n{text}");
        assert!(
            text.contains("could not send its session context"),
            "got:\n{text}"
        );
        Ok(())
    }

    #[test]
    fn the_monitor_argument_is_recognised_only_with_its_flag() -> Result<()> {
        assert!(
            !run_monitor_if_requested(["strobe.exe".to_string(), "--diagnose".to_string()]),
            "ordinary arguments must not start a monitor"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn an_argument_that_is_not_unicode_is_not_a_monitor_request() -> Result<()> {
        use std::os::unix::ffi::OsStringExt as _;
        let latin1 = OsString::from_vec(b"caf\xe9.synScene".to_vec());
        assert!(
            !run_monitor_if_requested([OsString::from("strobe"), latin1]),
            "a Latin-1 file name is an ordinary argument"
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_signals_are_named() -> Result<()> {
        assert!(signal_name(11).starts_with("SIGSEGV"), "11 is SIGSEGV");
        assert!(signal_name(6).starts_with("SIGABRT"), "6 is SIGABRT");
        Ok(())
    }

    /// A monitor state that was told hello with a log file, as the app does.
    fn greeted(dir: &Path) -> Result<MonitorState> {
        let log = dir.join("session.log");
        fs::write(
            &log,
            "   1.0s INFO  [main] t: perf: 60.0 fps over 60 s\n   2.0s INFO  [main] t: last line\n",
        )?;
        let mut state = MonitorState::default();
        state.received.apply(KIND_CONTEXT, b"scene.name=cathedral");
        state
            .received
            .apply(KIND_HELLO, log.to_string_lossy().as_bytes());
        Ok(state)
    }

    fn files_with(dir: &Path, needle: &str) -> Vec<String> {
        fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .filter(|name| name.contains(needle))
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn a_link_that_closes_with_no_goodbye_and_no_dump_leaves_an_unexplained_report() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "strobe-diag-test-{}-unexplained",
            std::process::id()
        ));
        fs::create_dir_all(&dir)?;
        let mut state = greeted(&dir)?;
        let notice = state.finish(&dir);
        let reports = files_with(&dir, "-unexplained.txt");
        let text = match reports.first() {
            Some(name) => fs::read_to_string(dir.join(name))?,
            None => String::new(),
        };
        fs::remove_dir_all(&dir)?;
        assert!(notice.is_none(), "no message box for an exit nobody saw");
        assert_eq!(reports.len(), 1, "one report: {reports:?}");
        for needle in [
            "unexplained exit",
            "last line",
            "perf: 60.0 fps",
            "cathedral",
        ] {
            assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
        }
        Ok(())
    }

    #[test]
    fn a_goodbye_leaves_no_report_and_neither_does_an_app_that_never_said_hello() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-diag-test-{}-goodbye", std::process::id()));
        fs::create_dir_all(&dir)?;
        let mut polite = greeted(&dir)?;
        polite.received.apply(KIND_GOODBYE, b"");
        polite.finish(&dir);
        MonitorState::default().finish(&dir);
        let reports = files_with(&dir, ".txt");
        fs::remove_dir_all(&dir)?;
        assert!(reports.is_empty(), "a clean exit left {reports:?}");
        Ok(())
    }

    #[test]
    fn a_stall_dump_is_reported_as_a_stall_and_does_not_end_the_monitor() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-diag-test-{}-stall", std::process::id()));
        fs::create_dir_all(&dir)?;
        let handler = monitor(dir.clone(), Duration::from_secs(60));
        handler.on_message(KIND_HELLO, b"".to_vec());
        handler.on_message(
            KIND_STALL,
            b"frame loop stalled for 10 s: scene cathedral".to_vec(),
        );
        handler.on_message(KIND_CONTEXT, b"scene.name=cathedral".to_vec());
        handler.on_message(KIND_NOTES_END, b"".to_vec());
        assert!(
            !handler.shutdown.load(Ordering::SeqCst),
            "a stall's notes do not stop the monitor"
        );
        let (file, dump) = handler.create_minidump_file()?;
        let name = dump
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let action = handler.on_minidump_created(Ok(MinidumpBinary {
            file,
            path: dump.clone(),
            contents: None,
        }));
        let reports = files_with(&dir, "stall-");
        let state = handler.state();
        let crashed = state.dump.is_some();
        drop(state);
        let text = fs::read_to_string(dump.with_extension("txt")).unwrap_or_default();
        fs::remove_dir_all(&dir)?;
        assert!(name.starts_with("stall-"), "the dump is a stall's: {name}");
        assert!(
            matches!(action, LoopAction::Continue),
            "the server keeps running"
        );
        assert!(!crashed, "a stall is not recorded as the crash");
        assert_eq!(reports.len(), 2, "a dump and a report: {reports:?}");
        for needle in ["frame loop stall", "stalled for 10 s", "cathedral"] {
            assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
        }
        Ok(())
    }

    #[test]
    fn a_dump_after_a_panic_reuses_the_panic_stem() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-diag-test-{}-stem", std::process::id()));
        fs::create_dir_all(&dir)?;
        let panic_txt = dir.join("crash-20261008-120000.txt");
        fs::write(&panic_txt, "panic report\n")?;
        let handler = monitor(dir.clone(), Duration::from_secs(60));
        handler.on_message(
            KIND_PANIC_REPORT,
            panic_txt.to_string_lossy().as_bytes().to_vec(),
        );
        let (_file, dump_path) = handler.create_minidump_file()?;
        let name = dump_path
            .file_name()
            .ok_or_else(|| anyhow!("dump has no name"))?
            .to_string_lossy()
            .into_owned();
        fs::remove_dir_all(&dir)?;
        assert_eq!(
            name, "crash-20261008-120000.dmp",
            "dump shares the panic stem"
        );
        Ok(())
    }

    /// A long-running process standing in for the monitor.
    #[cfg(unix)]
    fn stand_in_monitor() -> Result<Arc<Mutex<Child>>> {
        let child = Command::new("sleep")
            .arg("60")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Arc::new(Mutex::new(child)))
    }

    #[cfg(unix)]
    fn kill_and_reap(child: &Mutex<Child>) {
        let mut child = child.lock().unwrap_or_else(PoisonError::into_inner);
        // Test cleanup; the process may already be gone.
        child.kill().ok();
        // Reaping is all that matters here.
        child.wait().ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_monitor_that_dies_is_noticed_at_the_next_poll() -> Result<()> {
        let child = stand_in_monitor()?;
        let (_keep_open, stopped) = mpsc::channel();
        child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .kill()?;
        let started = Instant::now();
        let status = watch_monitor(&child, &stopped, Duration::from_millis(20));
        kill_and_reap(&child);
        let status = status.ok_or_else(|| anyhow!("a dead monitor went unnoticed"))?;
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "noticing took {:?}",
            started.elapsed()
        );
        assert!(!status.is_empty(), "the exit status is reported");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_living_monitor_is_never_reported_and_stopping_ends_the_watch() -> Result<()> {
        let child = stand_in_monitor()?;
        let (stop, stopped) = mpsc::channel::<()>();
        let watched = Arc::clone(&child);
        let watcher = std::thread::spawn(move || {
            watch_monitor(&watched, &stopped, Duration::from_millis(10))
        });
        // Many polls pass with the monitor alive.
        std::thread::sleep(Duration::from_millis(200));
        drop(stop);
        let outcome = watcher
            .join()
            .map_err(|_| anyhow!("the watcher thread panicked"))?;
        kill_and_reap(&child);
        assert_eq!(outcome, None, "a living monitor must not be reported");
        Ok(())
    }

    #[test]
    fn a_lost_monitor_becomes_one_diagnostics_failure() -> Result<()> {
        let _turn = crate::test_turns::failures();
        report_monitor_gone("exit status: 7");
        let reported = failure::recent(failure::KEPT)
            .iter()
            .map(ToString::to_string)
            .find(|text| text.contains("exit status: 7"))
            .ok_or_else(|| anyhow!("nothing was reported"))?;
        for needle in ["DIAGNOSTICS", "crash monitor", "no longer captured"] {
            assert!(
                reported.contains(needle),
                "missing `{needle}` in:\n{reported}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_dump_file_that_cannot_be_made_is_still_reported() -> Result<()> {
        let base =
            std::env::temp_dir().join(format!("strobe-diag-test-{}-nodump", std::process::id()));
        fs::create_dir_all(&base)?;
        // A file where the crashes folder should be: nothing can go in it.
        let blocker = base.join("not-a-dir");
        fs::write(&blocker, b"")?;
        let handler = monitor(blocker.join("crashes"), Duration::from_secs(60));
        handler
            .state()
            .received
            .apply(KIND_CRASH_INFO, b"native crash: SIGSEGV");
        let created = handler.create_minidump_file();
        let notice = handler.state().finish(&handler.dir);
        fs::remove_dir_all(&base)?;
        assert!(created.is_err(), "the dump file cannot be made");
        let notice = notice.ok_or_else(|| anyhow!("the crash must still be announced"))?;
        assert!(notice.dump.is_none(), "there is no dump");
        assert!(notice.summary.contains("SIGSEGV"), "{}", notice.summary);
        Ok(())
    }

    #[test]
    fn a_dump_that_failed_after_a_panic_is_written_into_its_report() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-diag-test-{}-panicdump", std::process::id()));
        fs::create_dir_all(&dir)?;
        let panic_report = dir.join("crash-20261008-120002.txt");
        fs::write(&panic_report, "panic report\n")?;
        let mut state = MonitorState::default();
        state
            .received
            .apply(KIND_PANIC_REPORT, panic_report.to_string_lossy().as_bytes());
        state.dump = Some(Err("disk full".to_string()));
        let notice = state.finish(&dir);
        let text = fs::read_to_string(&panic_report)?;
        fs::remove_dir_all(&dir)?;
        assert!(notice.is_none(), "the panic hook already told the person");
        assert!(
            text.contains("NOT WRITTEN") && text.contains("disk full"),
            "the report says the dump failed and why:\n{text}"
        );
        Ok(())
    }

    /// A monitor handler writing into `dir`, with `patience` for the notes.
    fn monitor(dir: PathBuf, patience: Duration) -> MonitorHandler {
        MonitorHandler {
            dir,
            connected: Arc::new(AtomicBool::new(true)),
            state: Arc::new(Mutex::new(MonitorState::default())),
            shutdown: Arc::new(AtomicBool::new(false)),
            notes_patience: patience,
        }
    }

    /// The crashed app asks for the dump first and sends its notes after,
    /// on its second connection; the monitor must keep reading after the
    /// dump and put them in the report (R-04). It used to stop the server
    /// as soon as the dump was written.
    #[test]
    fn the_monitor_keeps_reading_the_notes_after_the_dump() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-diag-test-{}-notes", std::process::id()));
        fs::create_dir_all(&dir)?;
        let handler = monitor(dir.clone(), Duration::from_secs(60));
        let (_file, dump) = handler.create_minidump_file()?;
        let after_dump = handler.on_minidump_created(Err(minidumper::Error::ProtocolError(
            "a stand-in for the dump",
        )));
        // The server drops the dump link after answering on it.
        let after_link = handler.on_client_disconnected(1);
        let early = handler.shutdown.load(Ordering::SeqCst);
        handler.on_message(KIND_CRASH_INFO, b"native crash: SIGSEGV (11)".to_vec());
        handler.on_message(KIND_CONTEXT, b"scene.name=cathedral\nframe=900".to_vec());
        handler.on_message(KIND_NOTES_END, Vec::new());
        let ended = handler.shutdown.load(Ordering::SeqCst);
        let notice = handler.state().finish(&dir);
        let report = notice
            .as_ref()
            .and_then(|notice| notice.report.as_deref())
            .map(fs::read_to_string)
            .transpose()?
            .unwrap_or_default();
        fs::remove_dir_all(&dir)?;
        assert!(
            after_dump == LoopAction::Continue,
            "the notes follow the dump"
        );
        assert!(
            after_link == LoopAction::Continue,
            "the notes link is still up"
        );
        assert!(!early, "nothing stopped the server before the notes");
        assert!(ended, "the end of the notes stops the server");
        assert!(dump.extension().is_some_and(|x| x == "dmp"), "a dump file");
        for needle in ["SIGSEGV", "cathedral", "900"] {
            assert!(report.contains(needle), "missing `{needle}` in:\n{report}");
        }
        Ok(())
    }

    /// A crashed app that stalls before its notes are done does not keep
    /// the monitor waiting: the report is written with what arrived.
    #[test]
    fn the_notes_have_a_deadline_after_the_dump() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-diag-test-{}-deadline", std::process::id()));
        fs::create_dir_all(&dir)?;
        let handler = monitor(dir.clone(), Duration::from_millis(50));
        let created = handler.create_minidump_file();
        let after_dump = handler.on_minidump_created(Err(minidumper::Error::ProtocolError(
            "a stand-in for the dump",
        )));
        let started = Instant::now();
        while !handler.shutdown.load(Ordering::SeqCst) && started.elapsed() < Duration::from_secs(5)
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        let stopped = handler.shutdown.load(Ordering::SeqCst);
        drop(created);
        fs::remove_dir_all(&dir)?;
        assert!(
            after_dump == LoopAction::Continue,
            "the notes follow the dump"
        );
        assert!(stopped, "the deadline never stopped the server");
        Ok(())
    }

    /// A dump slower than the notes' patience must not use it up: the
    /// deadline starts when the dump is written, not when it is asked for.
    /// It used to start in `create_minidump_file`, so a slow dump stopped
    /// the server before the notes were read.
    #[test]
    fn a_slow_dump_does_not_use_up_the_notes_deadline() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-diag-test-{}-slow", std::process::id()));
        fs::create_dir_all(&dir)?;
        let patience = Duration::from_millis(500);
        let handler = monitor(dir.clone(), patience);
        let created = handler.create_minidump_file();
        // The dump takes more than the patience.
        std::thread::sleep(patience * 3);
        let during_dump = handler.shutdown.load(Ordering::SeqCst);
        handler.on_minidump_created(Err(minidumper::Error::ProtocolError(
            "a stand-in for the dump",
        )));
        let right_after = handler.shutdown.load(Ordering::SeqCst);
        let started = Instant::now();
        while !handler.shutdown.load(Ordering::SeqCst) && started.elapsed() < Duration::from_secs(5)
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        let stopped = handler.shutdown.load(Ordering::SeqCst);
        drop(created);
        fs::remove_dir_all(&dir)?;
        assert!(!during_dump, "the dump used up the notes' deadline");
        assert!(!right_after, "the notes got no time after the dump");
        assert!(
            stopped,
            "the deadline never stopped the server after the dump"
        );
        Ok(())
    }

    /// A dump file that cannot be made still gives the notes a deadline:
    /// `minidumper` calls nothing more for that crash.
    #[test]
    fn a_failed_dump_file_still_starts_the_notes_deadline() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-diag-test-{}-nofile", std::process::id()));
        // A file where the folder should be: the dump file cannot be made.
        fs::write(&dir, b"not a folder")?;
        let handler = monitor(dir.clone(), Duration::from_millis(50));
        let created = handler.create_minidump_file();
        let started = Instant::now();
        while !handler.shutdown.load(Ordering::SeqCst) && started.elapsed() < Duration::from_secs(5)
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        let stopped = handler.shutdown.load(Ordering::SeqCst);
        fs::remove_file(&dir)?;
        assert!(created.is_err(), "the dump file was made inside a file");
        assert!(stopped, "the deadline never stopped the server");
        Ok(())
    }

    /// Everything the crash path formats goes into the buffer reserved at
    /// start-up: no allocation, so a crash inside the allocator still gets
    /// its notes sent (R-04).
    #[test]
    fn crash_path_notes_do_not_allocate() -> Result<()> {
        let _turn = crate::test_turns::failures();
        context::set("test.notes.scene", "cathedral");
        failure::report(
            Failure::new(Subsystem::Shader, "link").message("a failure the crash should carry"),
        );
        // As `start_monitor` does when it arms capture.
        let buffer = Mutex::new(Vec::with_capacity(MESSAGE_CAP));
        prime(&buffer);
        let mut buffer = buffer.lock().unwrap_or_else(PoisonError::into_inner);
        // What was sent, copied into memory reserved before measuring.
        let mut sent: Vec<(u32, usize)> = Vec::with_capacity(16);
        let mut copy: Vec<u8> = Vec::with_capacity(8 * MESSAGE_CAP);
        // The notes read the context with `try_lock`, by design, and other
        // tests in this binary hold that lock for a moment (one on purpose),
        // so a write can leave the context out. Each attempt must allocate
        // nothing; retry until one finds the lock free.
        for _attempt in 0..100 {
            sent.clear();
            copy.clear();
            let info = allocation_counter::measure(|| {
                write_notes(
                    &mut buffer,
                    |kind, bytes| {
                        if sent.len() < sent.capacity()
                            && copy.len() + bytes.len() <= copy.capacity()
                        {
                            sent.push((kind, bytes.len()));
                            copy.extend_from_slice(bytes);
                        }
                    },
                    |out| {
                        std::fmt::Write::write_fmt(
                            out,
                            format_args!("native crash: {} ({})", "SIGSEGV", 11),
                        )
                        .ok();
                    },
                );
            });
            assert_eq!(info.count_total, 0, "the crash path allocated: {info:?}");
            if copy.windows(b"cathedral".len()).any(|w| w == b"cathedral") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        context::remove("test.notes.scene");
        let text = String::from_utf8_lossy(&copy).into_owned();
        let kinds: Vec<u32> = sent.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(
            kinds.first(),
            Some(&KIND_CRASH_INFO),
            "the headline first: {kinds:?}"
        );
        assert_eq!(
            kinds.last(),
            Some(&KIND_NOTES_END),
            "the end marker last: {kinds:?}"
        );
        for needle in [
            "SIGSEGV (11)",
            "cathedral",
            "a failure the crash should carry",
        ] {
            assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
        }
        assert!(
            sent.iter().all(|(_, len)| *len <= MESSAGE_CAP),
            "every note within the socket's limit: {sent:?}"
        );
        Ok(())
    }

    #[test]
    fn the_monitors_trouble_is_written_to_a_file() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-diag-test-{}-trouble", std::process::id()));
        fs::create_dir_all(&dir)?;
        write_trouble(&dir, "strobe crash monitor: report: denied");
        let text = fs::read_to_string(dir.join(MONITOR_LOG)).unwrap_or_default();
        fs::remove_dir_all(&dir)?;
        assert!(
            text.contains("report: denied"),
            "the stderr nobody reads is not the only copy: {text:?}"
        );
        Ok(())
    }

    #[test]
    fn the_report_and_notice_come_from_the_recorded_dump() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-diag-test-{}-finish", std::process::id()));
        fs::create_dir_all(&dir)?;
        let mut state = MonitorState::default();
        let nothing = state.finish(&dir);
        state
            .received
            .apply(KIND_CRASH_INFO, b"native crash: SIGSEGV");
        state.stem = Some("crash-20261008-120001".to_string());
        state.dump = Some(Ok(dir.join("crash-20261008-120001.dmp")));
        let notice = state.finish(&dir);
        let report = dir.join("crash-20261008-120001.txt");
        let written = report.is_file();
        let again = state.finish(&dir);
        fs::remove_dir_all(&dir)?;
        assert!(nothing.is_none(), "no dump request, nothing to tell");
        let notice = notice.ok_or_else(|| anyhow!("a dump must be announced"))?;
        assert_eq!(notice.kind, CrashKind::Native, "a native notice");
        assert_eq!(notice.report.as_deref(), Some(report.as_path()), "report");
        assert!(written, "the companion report is written");
        assert!(again.is_none(), "one dump is announced once");
        Ok(())
    }
}

// ============================================================================
// Module:       strobe_diag::panic_hook
// Description:  The panic hook: message, location, thread, backtrace, session
//               context and log tail written to crash-*.txt before the
//               process aborts.
//
// Dependencies: strobe_diag::{report, context, logger, failure, notify, paths}
// ============================================================================

//! The panic hook.
//!
//! Release builds use `panic = "abort"`: a panic runs the hook and then the
//! process aborts, with no unwinding and no `Drop`. The hook therefore does
//! all the work, in this order, so the most valuable evidence is on disk
//! first:
//!
//! 1. capture the backtrace (`force_capture`, regardless of
//!    `RUST_BACKTRACE`) and the context;
//! 2. write `crash-*.txt` and log the panic;
//! 3. flush the session log;
//! 4. run the previous hook (the default one prints the message and
//!    location to stderr);
//! 5. run the app's notifier.
//!
//! A second thread panicking while the first is reporting waits, for at
//! most [`SECOND_PANIC_WAIT`], for that report to finish, then runs the
//! previous hook. Under `panic = "abort"` the process dies as soon as the
//! second hook returns, so returning at once could cut the first report
//! short; the bound means reporting never deadlocks across threads. A panic inside the hook on the same thread is not caught at
//! all: the standard library aborts at once ("panicked while processing
//! panic"), so the hook must not panic.
//!
//! When the process then aborts, the native handler in [`crate::crash`]
//! fires for the abort signal and writes a minidump. It reuses this
//! report's file stem so the pair is `crash-X.txt` plus `crash-X.dmp`,
//! rather than two reports for one crash. See [`last_report`].

use crate::notify::{self, CrashKind, CrashNotice};
use crate::report::{self, CrashReport};
use crate::{context, failure, logger, paths};
use std::backtrace::Backtrace;
use std::panic::PanicHookInfo;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long a second panicking thread waits for the first one's report.
const SECOND_PANIC_WAIT: Duration = Duration::from_secs(2);

/// Log records included in a crash report.
pub const LOG_TAIL: usize = 200;

/// Structured failures included in a crash report.
const FAILURE_TAIL: usize = 20;

static INSTALLED: AtomicBool = AtomicBool::new(false);
static REPORTING: AtomicBool = AtomicBool::new(false);
static LAST_REPORT: Mutex<Option<(PathBuf, Instant)>> = Mutex::new(None);

/// Where the most recent panic report was written, if a panic has been
/// reported. Never blocks: the native crash handler calls this from a
/// compromised context.
pub fn last_report() -> Option<PathBuf> {
    fresh(LAST_REPORT.try_lock().ok()?.as_ref()?, Instant::now())
}

/// [`last_report`]'s path written to `out`, allocating nothing, for the
/// native crash path (R-04). `false`, writing nothing, when there is no
/// recent report or another thread holds it.
pub(crate) fn try_write_last_report(out: &mut impl std::fmt::Write) -> bool {
    let Ok(last) = LAST_REPORT.try_lock() else {
        return false;
    };
    match last.as_ref() {
        Some((path, written))
            if Instant::now().saturating_duration_since(*written) <= REPORT_RECENT =>
        {
            write!(out, "{}", path.display()).is_ok()
        }
        Some(_) | None => false,
    }
}

/// The report's path when it was written recently enough to be the panic
/// a native abort now follows.
fn fresh(entry: &(PathBuf, Instant), now: Instant) -> Option<PathBuf> {
    let (path, written) = entry;
    (now.saturating_duration_since(*written) <= REPORT_RECENT).then(|| path.clone())
}

/// How recent a panic report must be to belong to a native abort now.
/// Under `panic = "abort"` the abort follows the report at once. A dev
/// build can catch a panic and run on; a native crash hours later is not
/// that panic's, and must get its own report and notice.
const REPORT_RECENT: Duration = Duration::from_secs(30);

/// Installs the panic hook, chaining to whatever hook was set before.
/// Calling it again does nothing.
pub fn install_panic_hook() {
    install_with(paths::crashes_dir);
}

/// [`install_panic_hook`] with the crashes directory chosen by `dir`, so
/// tests can write somewhere disposable.
pub(crate) fn install_with(dir: impl Fn() -> PathBuf + Send + Sync + 'static) {
    if INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if REPORTING
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            wait_until_clear(&REPORTING, SECOND_PANIC_WAIT);
            previous(info);
            return;
        }
        let notice = handle(info, &dir());
        previous(info);
        if let Some(notice) = notice {
            notify::notify(&notice);
        }
        REPORTING.store(false, Ordering::SeqCst);
    }));
}

/// Waits until `flag` is false or `limit` passes; true when it cleared.
fn wait_until_clear(flag: &AtomicBool, limit: Duration) -> bool {
    let started = Instant::now();
    while flag.load(Ordering::SeqCst) {
        if started.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

/// The panic message: the payload when it is a string, otherwise a note.
fn message_of(info: &PanicHookInfo<'_>) -> String {
    info.payload_as_str()
        .map_or_else(|| "(non-string panic payload)".to_string(), str::to_string)
}

fn handle(info: &PanicHookInfo<'_>, dir: &std::path::Path) -> Option<CrashNotice> {
    let backtrace = Backtrace::force_capture().to_string();
    let message = message_of(info);
    let location = info
        .location()
        .map_or_else(|| "unknown".to_string(), ToString::to_string);
    let thread = std::thread::current();
    let thread_name = thread.name().unwrap_or("<unnamed>").to_string();

    log::error!(target: "strobe_diag::panic", "panic on thread `{thread_name}` at {location}: {message}");
    let report = CrashReport {
        kind: "panic".to_string(),
        headline: message.clone(),
        details: vec![
            ("location".to_string(), location),
            ("thread".to_string(), thread_name),
        ],
        context: context::snapshot(),
        failures: failure::recent(FAILURE_TAIL)
            .iter()
            .map(ToString::to_string)
            .collect(),
        log: logger::recent_lines(LOG_TAIL),
        backtrace: Some(backtrace),
        probe_system: false,
    };

    let written =
        report::claim_stem(dir).and_then(|stem| report::write_text(dir, &stem, &report.render()));
    let path = match written {
        Ok(path) => {
            log::error!(target: "strobe_diag::panic", "crash report written to {}", path.display());
            *LAST_REPORT.lock().unwrap_or_else(PoisonError::into_inner) =
                Some((path.clone(), Instant::now()));
            Some(path)
        }
        Err(error) => {
            log::error!(target: "strobe_diag::panic", "could not write crash report in {}: {error}", dir.display());
            None
        }
    };
    logger::flush(logger::CRASH_FLUSH_TIMEOUT);
    Some(CrashNotice {
        kind: CrashKind::Panic,
        summary: message,
        report: path,
        dump: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};
    use std::fs;

    #[test]
    fn a_second_panicker_waits_for_the_first_report_but_not_for_ever() -> Result<()> {
        static BUSY: AtomicBool = AtomicBool::new(true);
        let finisher = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(80));
            BUSY.store(false, Ordering::SeqCst);
        });
        let started = Instant::now();
        assert!(
            wait_until_clear(&BUSY, Duration::from_secs(5)),
            "it should see the first report finish"
        );
        assert!(
            started.elapsed() >= Duration::from_millis(60),
            "it returned before the first report was done"
        );
        finisher.join().map_err(|_| anyhow!("finisher panicked"))?;

        static STUCK: AtomicBool = AtomicBool::new(true);
        let started = Instant::now();
        assert!(
            !wait_until_clear(&STUCK, Duration::from_millis(100)),
            "a report that never finishes must not hold the panic for ever"
        );
        assert!(
            started.elapsed() >= Duration::from_millis(100),
            "it gave up before the bound"
        );
        Ok(())
    }

    #[test]
    fn an_old_panic_report_is_not_claimed_by_a_later_native_crash() -> Result<()> {
        let written = Instant::now();
        let entry = (PathBuf::from("crash-20261008-120003.txt"), written);
        assert_eq!(
            fresh(&entry, written + Duration::from_secs(1)),
            Some(entry.0.clone()),
            "the abort right after a panic finds its report"
        );
        let later = written
            .checked_add(Duration::from_secs(3600))
            .ok_or_else(|| anyhow!("clock overflow"))?;
        assert_eq!(
            fresh(&entry, later),
            None,
            "a dev build's caught panic an hour ago is not this crash's report"
        );
        Ok(())
    }

    #[test]
    fn a_panic_leaves_a_report_with_message_location_thread_and_backtrace() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-diag-test-{}-panic", std::process::id()));
        let target = dir.clone();
        let _turn = crate::test_turns::panic_hook();
        install_with(move || target.clone());
        context::set("test.panic", "context-survives");

        let outcome = std::thread::Builder::new()
            .name("render-test".to_string())
            .spawn(|| {
                std::panic::catch_unwind(|| {
                    // A real panic, raised without the panic macros the
                    // workspace denies: an out-of-bounds index.
                    let values = std::hint::black_box(vec![1_u8]);
                    std::hint::black_box(values[std::hint::black_box(7)]);
                })
            })?
            .join();
        assert!(outcome.is_ok(), "the worker thread itself should not die");

        let report_path = last_report().ok_or_else(|| anyhow!("no report recorded"))?;
        let text = fs::read_to_string(&report_path)?;
        fs::remove_dir_all(&dir)?;
        for needle in [
            "kind:    panic",
            "index out of bounds",
            "thread: render-test",
            "location:",
            "panic_hook.rs",
            "test.panic",
            "context-survives",
            "Backtrace",
        ] {
            assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
        }
        Ok(())
    }
}

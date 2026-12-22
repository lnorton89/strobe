// ============================================================================
// Module:       crash_pipeline (integration test)
// Description:  Runs the crash_demo example as a real process and checks the
//               files a panic, an abort and a stack overflow leave behind.
//
// Dependencies: anyhow; the crash_demo example binary built by cargo test
// ============================================================================

//! End-to-end crash capture.
//!
//! These tests start the `crash_demo` example, let it fail on purpose, and
//! read what it left in a scratch `STROBE_DIAG_DIR`. They exercise what
//! unit tests cannot: a real signal handler, a real second process writing
//! a real minidump, and the file stem shared by a report and its dump.
//!
//! `cargo test -p strobe-diag` builds the example first. Running only this
//! test target (`--test crash_pipeline`) does not, and the test says so.
//! The native-crash tests are Linux-only: they rely on `abort()` reaching
//! the signal handler, which on Windows it does not (a fast-fail bypasses
//! exception filters).

use anyhow::{Context, Result, anyhow};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn demo_path() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let profile_dir = exe
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| anyhow!("test binary has no profile directory: {}", exe.display()))?;
    let path = profile_dir
        .join("examples")
        .join(format!("crash_demo{}", std::env::consts::EXE_SUFFIX));
    if !path.exists() {
        return Err(anyhow!(
            "{} is missing; run `cargo test -p strobe-diag` (which builds examples), \
             or `cargo build -p strobe-diag --example crash_demo` first",
            path.display()
        ));
    }
    Ok(path)
}

fn scratch(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "strobe-diag-pipeline-{}-{name}",
        std::process::id()
    ))
}

/// Runs the demo in `mode` and returns the crashes directory.
fn run_demo(mode: &str, dir: &Path) -> Result<PathBuf> {
    run_demo_with(mode, dir, &[])
}

/// [`run_demo`] with extra environment variables.
fn run_demo_with(mode: &str, dir: &Path, env: &[(&str, &str)]) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    Command::new(demo_path()?)
        .arg(mode)
        .envs(env.iter().copied())
        .env("STROBE_DIAG_DIR", dir)
        .env_remove("STROBE_LOG")
        .env_remove("STROBE_NO_CRASH_MONITOR")
        .output()
        .with_context(|| format!("running crash_demo {mode}"))?;
    Ok(dir.join("crashes"))
}

/// Files in `dir` with extension `ext`, waiting up to ten seconds for at
/// least one (the monitor writes its report just after the process dies).
fn wait_for(dir: &Path, ext: &str) -> Result<Vec<PathBuf>> {
    let started = Instant::now();
    loop {
        let found: Vec<PathBuf> = fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.path())
                    .filter(|path| path.extension().is_some_and(|found| found == ext))
                    .collect()
            })
            .unwrap_or_default();
        if !found.is_empty() {
            return Ok(found);
        }
        if started.elapsed() > Duration::from_secs(10) {
            return Err(anyhow!("no .{ext} appeared in {}", dir.display()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn first_text(dir: &Path) -> Result<String> {
    let reports = wait_for(dir, "txt")?;
    let path = reports
        .first()
        .ok_or_else(|| anyhow!("no report in {}", dir.display()))?;
    Ok(fs::read_to_string(path)?)
}

#[test]
fn a_panic_leaves_a_report_with_context_failures_log_and_backtrace() -> Result<()> {
    let dir = scratch("panic");
    let crashes = run_demo("panic", &dir)?;
    let text = first_text(&crashes)?;
    fs::remove_dir_all(&dir)?;
    for needle in [
        "kind:    panic",
        "index out of bounds",
        "scene.name",
        "09-sdf-cathedral",
        "SHADER",
        "message=unexpected token",
        "demo is about to fail",
        "Backtrace",
    ] {
        assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
    }
    Ok(())
}

/// R-12: an exit with no goodbye and no dump is told from a clean one. The
/// demo's `vanish` mode ends the process the way End Task does.
#[test]
fn an_exit_with_no_goodbye_leaves_an_unexplained_report() -> Result<()> {
    let dir = scratch("vanish");
    let crashes = run_demo("vanish", &dir)?;
    let reports = wait_for(&crashes, "txt")?;
    let name = reports
        .first()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let text = first_text(&crashes)?;
    fs::remove_dir_all(&dir)?;
    assert!(name.ends_with("-unexplained.txt"), "report was {name}");
    for needle in [
        "unexplained exit",
        "demo is about to fail",
        "09-sdf-cathedral",
    ] {
        assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
    }
    Ok(())
}

/// R-13: a frozen frame loop is logged after three seconds and dumped
/// after ten, and the process is not stopped (it finishes normally).
#[test]
fn a_frozen_frame_loop_leaves_a_stall_report_and_the_process_lives() -> Result<()> {
    let dir = scratch("hang");
    let crashes = run_demo("hang", &dir)?;
    let stalls: Vec<String> = fs::read_dir(&crashes)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with("stall-"))
                .collect()
        })
        .unwrap_or_default();
    let text = match stalls.iter().find(|name| name.ends_with(".txt")) {
        Some(name) => fs::read_to_string(crashes.join(name))?,
        None => String::new(),
    };
    let logs = wait_for(&dir.join("logs"), "log")?;
    let log = fs::read_to_string(logs.first().ok_or_else(|| anyhow!("no log"))?)?;
    fs::remove_dir_all(&dir)?;
    assert!(
        text.contains("frame loop stalled for") && text.contains("scene cathedral")
            || text.contains("09-sdf-cathedral"),
        "stall report was:\n{text}"
    );
    assert!(
        log.contains("frame loop stalled for"),
        "the log was:\n{log}"
    );
    assert!(log.contains("frame loop recovered"), "the log was:\n{log}");
    assert!(
        log.contains("demo finished normally"),
        "the process was stopped:\n{log}"
    );
    if cfg!(windows) {
        assert!(
            stalls.iter().any(|name| name.ends_with(".dmp")),
            "no stall dump among {stalls:?}"
        );
    }
    Ok(())
}

/// A run that says goodbye leaves nothing, on any platform (the Linux-only
/// twin above also checks the log).
#[test]
fn a_clean_exit_says_goodbye_and_leaves_no_report() -> Result<()> {
    let dir = scratch("goodbye");
    let crashes = run_demo("ok", &dir)?;
    // The monitor writes its report just after the link closes.
    std::thread::sleep(Duration::from_secs(2));
    let left = fs::read_dir(&crashes).map(Iterator::count).unwrap_or(0);
    fs::remove_dir_all(&dir).ok();
    assert_eq!(left, 0, "a clean exit left {left} crash files");
    Ok(())
}

/// The abort that leaves no dump on Windows (a fast-fail) still leaves a
/// report now: the unexplained one. On Linux it is the native crash's.
#[test]
fn an_abort_leaves_a_report_on_every_platform() -> Result<()> {
    let dir = scratch("abort-any");
    let crashes = run_demo("abort", &dir)?;
    let text = first_text(&crashes)?;
    fs::remove_dir_all(&dir)?;
    assert!(
        text.contains("unexplained exit") || text.contains("native crash"),
        "an abort left no usable report:\n{text}"
    );
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn an_abort_leaves_a_minidump_and_a_companion_report() -> Result<()> {
    let dir = scratch("abort");
    let crashes = run_demo("abort", &dir)?;
    let text = first_text(&crashes)?;
    let dumps = wait_for(&crashes, "dmp")?;
    let header = fs::read(dumps.first().ok_or_else(|| anyhow!("no dump"))?)?;
    fs::remove_dir_all(&dir)?;
    assert_eq!(header.get(..4), Some(&b"MDMP"[..]), "not a minidump");
    for needle in [
        "kind:    native crash",
        "SIGABRT",
        "09-sdf-cathedral",
        "frame",
    ] {
        assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn a_stack_overflow_leaves_a_minidump_and_a_companion_report() -> Result<()> {
    let dir = scratch("overflow");
    let crashes = run_demo("overflow", &dir)?;
    let text = first_text(&crashes)?;
    let dumps = wait_for(&crashes, "dmp")?;
    fs::remove_dir_all(&dir)?;
    assert!(!dumps.is_empty(), "no minidump written");
    assert!(text.contains("SIGSEGV"), "report was:\n{text}");
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn a_clean_run_leaves_a_log_and_no_crash_files() -> Result<()> {
    let dir = scratch("clean");
    let crashes = run_demo("ok", &dir)?;
    let logs = wait_for(&dir.join("logs"), "log")?;
    let text = fs::read_to_string(logs.first().ok_or_else(|| anyhow!("no log"))?)?;
    let crash_files = fs::read_dir(&crashes).map(Iterator::count).unwrap_or(0);
    fs::remove_dir_all(&dir)?;
    assert!(text.contains("demo finished normally"), "log was:\n{text}");
    assert_eq!(crash_files, 0, "a clean run must not leave crash files");
    Ok(())
}

/// The monitor's notice is a message box that waits for a click. The
/// crashed app must not wait with it: until the monitor acknowledges the
/// dump the app sits frozen inside its crash handler, so an unattended show
/// (or a launcher waiting to restart it) would stay stuck on a hung window
/// for as long as nobody dismisses the box.
#[cfg(target_os = "linux")]
#[test]
fn a_crashed_app_exits_while_the_monitor_notice_is_still_up() -> Result<()> {
    let dir = scratch("held-notice");
    fs::create_dir_all(&dir)?;
    let mut child = Command::new(demo_path()?)
        .arg("abort")
        .env("STROBE_DIAG_DIR", &dir)
        .env("STROBE_DEMO_NOTIFY_HOLD_MS", "20000")
        .env_remove("STROBE_LOG")
        .env_remove("STROBE_NO_CRASH_MONITOR")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .context("starting crash_demo abort")?;
    let crashes = dir.join("crashes");
    let dumps = wait_for(&crashes, "dmp");
    let started = Instant::now();
    let mut exited = None;
    while started.elapsed() < Duration::from_secs(8) {
        if let Some(status) = child.try_wait()? {
            exited = Some(status);
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if exited.is_none() {
        // Leave nothing running when the check fails.
        child.kill().ok();
        child.wait().ok();
    }
    let report = wait_for(&crashes, "txt");
    fs::remove_dir_all(&dir).ok();
    dumps?;
    report?;
    assert!(
        exited.is_some(),
        "the crashed app was still alive 8 s after its dump, held by the monitor's notice"
    );
    Ok(())
}

/// Whether process `pid` is still running.
fn is_running(pid: u32) -> bool {
    if cfg!(windows) {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .split_whitespace()
                    .any(|word| word == pid.to_string())
            })
            .unwrap_or(false)
    } else if cfg!(target_os = "linux") {
        Path::new(&format!("/proc/{pid}")).exists()
    } else {
        // macOS has no `/proc`; `ps` fails for a process that is gone.
        Command::new("ps")
            .args(["-p", &pid.to_string()])
            .output()
            .is_ok_and(|output| output.status.success())
    }
}

/// An unattended run's monitor leaves once it has written the report: no
/// process is left behind to pile up after each crash and lock the program
/// file against an update.
#[test]
fn the_monitor_exits_after_a_crash_once_its_report_is_written() -> Result<()> {
    for mode in ["abort", "overflow"] {
        let dir = scratch(&format!("monitor-exits-{mode}"));
        let crashes = run_demo_with(mode, &dir, &[("STROBE_DEMO_UNATTENDED", "1")])?;
        let report = wait_for(&crashes, "txt");
        let pid: Option<u32> = fs::read_to_string(dir.join("monitor.pid"))
            .ok()
            .and_then(|text| text.trim().parse().ok());
        let started = Instant::now();
        let mut gone = false;
        while let Some(pid) = pid {
            if !is_running(pid) {
                gone = true;
                break;
            }
            if started.elapsed() > Duration::from_secs(8) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        fs::remove_dir_all(&dir).ok();
        report?;
        assert!(pid.is_some(), "{mode}: the demo did not name its monitor");
        assert!(
            gone,
            "{mode}: the monitor was still running 8 s after the crash"
        );
    }
    Ok(())
}

/// A watched run's monitor leaves too, though the notifier never comes back,
/// as one that waits for a message box nobody clicks: on the T480 one stayed
/// after a driver crash until it was ended by hand (D1178).
#[test]
fn a_notice_nobody_dismisses_does_not_keep_the_monitor() -> Result<()> {
    let dir = scratch("monitor-notice");
    let crashes = run_demo_with("overflow", &dir, &[("STROBE_DEMO_NOTIFY_HOLD_MS", "45000")])?;
    let report = wait_for(&crashes, "txt");
    let pid: u32 = fs::read_to_string(dir.join("monitor.pid"))?
        .trim()
        .parse()?;
    let started = Instant::now();
    while is_running(pid) && started.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(200));
    }
    let gone = !is_running(pid);
    // A monitor that waited is gone too once the notifier is done, but says
    // nothing.
    let told = dir.join("notified").exists();
    let trouble = fs::read_to_string(crashes.join("monitor.log")).unwrap_or_default();
    fs::remove_dir_all(&dir).ok();
    report?;
    assert!(gone, "the monitor was still there after a minute");
    assert!(told, "the notice was raised first");
    assert!(
        trouble.contains("did not come back"),
        "it says why it left: {trouble}"
    );
    Ok(())
}

/// A file name that is not valid Unicode on the command line must not end
/// the run before the logger and the panic hook exist.
#[cfg(target_os = "linux")]
#[test]
fn an_argument_that_is_not_unicode_does_not_stop_the_run() -> Result<()> {
    use std::os::unix::ffi::OsStringExt as _;
    let dir = scratch("latin1");
    fs::create_dir_all(&dir)?;
    let output = Command::new(demo_path()?)
        .arg("ok")
        .arg(std::ffi::OsString::from_vec(b"caf\xe9.synScene".to_vec()))
        .env("STROBE_DIAG_DIR", &dir)
        .env_remove("STROBE_LOG")
        .output()
        .context("running crash_demo ok")?;
    let logs = wait_for(&dir.join("logs"), "log");
    fs::remove_dir_all(&dir).ok();
    assert!(
        output.status.success(),
        "the demo failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    logs?;
    Ok(())
}

/// Whether `path` appears within `limit`.
#[cfg(target_os = "linux")]
fn appears(path: &Path, limit: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        if path.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    path.exists()
}

/// A run marked unattended (a screenshot run, a worker) must not leave a
/// message box behind in its monitor: the box would wait for a click, and
/// whatever waits for the run's process tree would wait with it.
#[cfg(target_os = "linux")]
#[test]
fn an_unattended_run_raises_no_notice_from_its_monitor() -> Result<()> {
    let watched = scratch("watched");
    let crashes = run_demo("abort", &watched)?;
    let watched_report = wait_for(&crashes, "txt");
    let watched_told = appears(&watched.join("notified"), Duration::from_secs(10));

    let quiet = scratch("unattended");
    let crashes = run_demo_with("abort", &quiet, &[("STROBE_DEMO_UNATTENDED", "1")])?;
    let quiet_report = wait_for(&crashes, "txt");
    let quiet_dump = wait_for(&crashes, "dmp");
    // The notice would follow the report at once.
    let quiet_told = appears(&quiet.join("notified"), Duration::from_secs(2));
    fs::remove_dir_all(&watched).ok();
    fs::remove_dir_all(&quiet).ok();

    watched_report?;
    assert!(watched_told, "a watched run's monitor raises its notice");
    quiet_report?;
    quiet_dump?;
    assert!(
        !quiet_told,
        "the monitor of an unattended run raised a notice"
    );
    Ok(())
}

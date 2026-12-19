// ============================================================================
// Module:       diagnose_probes (integration test)
// Description:  The real `strobe --diagnose` with probe children that hang,
//               crash or leave a process holding their output: it must
//               still finish in bounded time and leave no probe behind.
//
// Dependencies: anyhow
// ============================================================================

//! `--diagnose` survives a bad probe (R-14, D955).
//!
//! The package lane runs `strobe --diagnose` on a machine with no GPU, where
//! a probe can hang in a driver or crash with a report window waiting for a
//! click, and gives it sixty seconds. A probe child is told to misbehave
//! with `STROBE_DIAGNOSE_PROBE_FAULT` (a hook for this test), the deadline
//! is shortened with `STROBE_DIAGNOSE_PROBE_DEADLINE_MS`, and the run must
//! exit well inside the lane's limit, with a row for what went wrong, and
//! with every probe process gone.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn scratch(name: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    std::env::temp_dir().join(format!(
        "strobe-diagnose-probes-{name}-{}-{stamp}",
        std::process::id()
    ))
}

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
    } else {
        Path::new(&format!("/proc/{pid}")).exists()
    }
}

/// Runs `--diagnose` with every probe misbehaving as `fault`; returns the
/// report text, how long it took, and the probes' process ids.
fn diagnose_with(fault: &str) -> Result<(String, Duration, Vec<u32>)> {
    let dir = scratch(fault);
    std::fs::create_dir_all(&dir)?;
    let started = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_strobe"))
        .arg("--diagnose")
        .env("STROBE_DIAG_DIR", &dir)
        .env("STROBE_NO_CRASH_MONITOR", "1")
        .env("STROBE_DIAGNOSE_PROBE_FAULT", fault)
        .env("STROBE_DIAGNOSE_PROBE_DEADLINE_MS", "1500")
        .stdin(std::process::Stdio::null())
        .output()
        .context("running strobe --diagnose")?;
    let took = started.elapsed();
    let mut pids = Vec::new();
    for entry in std::fs::read_dir(&dir)?.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("probe-")
            && name.ends_with(".pid")
            && let Some(pid) = std::fs::read_to_string(entry.path())
                .ok()
                .and_then(|text| text.trim().parse().ok())
        {
            pids.push(pid);
        }
    }
    // Best effort: the folder is scratch.
    let _removed = std::fs::remove_dir_all(&dir);
    if !output.status.success() {
        bail!("--diagnose exited with {}", output.status);
    }
    Ok((
        String::from_utf8_lossy(&output.stdout).into_owned(),
        took,
        pids,
    ))
}

/// Waits a few seconds for every process in `pids` to be gone.
fn all_gone(pids: &[u32]) -> bool {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(5) {
        if !pids.iter().any(|pid| is_running(*pid)) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

#[test]
fn probes_that_hang_are_ended_and_the_report_says_so() -> Result<()> {
    let (report, took, pids) = diagnose_with("hang")?;
    assert!(
        took < Duration::from_secs(40),
        "--diagnose took {took:?} with every probe hung"
    );
    assert!(
        report.contains("timed out"),
        "a hung probe is a timed out row: {report}"
    );
    assert!(!pids.is_empty(), "no probe reported its process id");
    assert!(all_gone(&pids), "a hung probe was left running: {pids:?}");
    Ok(())
}

#[test]
fn probes_that_crash_leave_a_row_and_no_process() -> Result<()> {
    let (report, took, pids) = diagnose_with("crash")?;
    assert!(
        took < Duration::from_secs(40),
        "--diagnose took {took:?} with every probe crashing"
    );
    assert!(
        report.contains("without a row") || report.contains("timed out"),
        "a crashed probe is a row: {report}"
    );
    assert!(!pids.is_empty(), "no probe reported its process id");
    assert!(
        all_gone(&pids),
        "a crashed probe was left running: {pids:?}"
    );
    Ok(())
}

#[test]
fn a_process_holding_a_probes_output_does_not_hold_the_report() -> Result<()> {
    let (report, took, _) = diagnose_with("orphan")?;
    assert!(
        took < Duration::from_secs(30),
        "--diagnose waited for a process the probes left behind: {took:?}"
    );
    assert!(
        report.contains("probe.fault"),
        "the rows the probe did print are kept: {report}"
    );
    Ok(())
}

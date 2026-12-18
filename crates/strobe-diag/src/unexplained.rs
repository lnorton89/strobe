// ============================================================================
// Module:       strobe_diag::unexplained
// Description:  The report for an exit nobody explained: the app's link to
//               its crash monitor closed with no goodbye and no dump (R-12).
//
// Dependencies: strobe_diag::report
// ============================================================================

//! An exit with no crash report, told from a clean one (R-12).
//!
//! A panic leaves a report and a native crash leaves a dump. `abort()` on
//! Windows (a fast-fail that no exception filter sees), an allocation
//! failure, End Task and a power cut leave neither, and the session log
//! just stops. What does survive is the monitor process: it sees the app's
//! link close. A clean shutdown says goodbye first
//! ([`crate::crash::MonitorHandle`]'s drop), so a link that closes without
//! one is an exit nobody explained, and the monitor writes
//! `crash-<stamp>-unexplained.txt` from what the app told it at start
//! (the log file's path and the session facts) and what the log file holds.
//!
//! Everything here is a pure function of text, so the report is tested
//! without a process to kill.

use crate::report::CrashReport;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// How much of the end of the log file is read: enough for the log tail
/// and the last minute's `perf:` line, not a whole session.
pub(crate) const TAIL_BYTES: u64 = 256 * 1024;

/// The stem's suffix that marks the report.
pub(crate) const SUFFIX: &str = "-unexplained";

/// The last `bytes` of the file at `path` as text (a cut first line is
/// dropped), or `None` if it cannot be read.
pub(crate) fn read_tail(path: &Path, bytes: u64) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let start = length.saturating_sub(bytes);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut raw = Vec::new();
    file.take(bytes).read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    if start == 0 {
        return Some(text);
    }
    // The first line is probably cut in half.
    Some(
        text.split_once('\n')
            .map_or_else(String::new, |(_, rest)| rest.to_string()),
    )
}

/// The last `count` lines of `text`, oldest first.
pub(crate) fn last_lines(text: &str, count: usize) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let from = lines.len().saturating_sub(count);
    lines[from..]
        .iter()
        .map(|line| (*line).to_string())
        .collect()
}

/// The newest `perf:` line (the once-a-minute summary of `stats.rs`).
pub(crate) fn last_perf_line(text: &str) -> Option<String> {
    text.lines()
        .rev()
        .find(|line| line.contains(" perf: "))
        .map(str::to_string)
}

/// The report for an exit with no goodbye. `log_text` is the end of the
/// session log and `context` what the app sent at start.
pub(crate) fn report(
    context: Vec<(String, String)>,
    log_path: &Path,
    log_text: Option<&str>,
    log_tail: usize,
    note: Option<&str>,
) -> CrashReport {
    let mut details = vec![
        ("log".to_string(), log_path.display().to_string()),
        (
            "what this means".to_string(),
            "the app's link to its monitor closed with no goodbye and no crash dump: \
             an abort the exception filter never saw (on Windows `abort()` is a fast-fail), \
             an allocation failure, End Task, a power cut or a hard kill"
                .to_string(),
        ),
    ];
    if let Some(note) = note {
        details.push(("last note from the app".to_string(), note.to_string()));
    }
    details.push((
        "last perf line".to_string(),
        log_text
            .and_then(last_perf_line)
            .unwrap_or_else(|| "(none in the end of the log)".to_string()),
    ));
    details.push((
        "context".to_string(),
        "the facts as they were when the app connected; the log tail has the rest".to_string(),
    ));
    CrashReport {
        kind: "unexplained exit".to_string(),
        headline: "the process ended with no goodbye, no panic report and no dump".to_string(),
        details,
        context,
        failures: Vec::new(),
        log: log_text.map_or_else(Vec::new, |text| last_lines(text, log_tail)),
        backtrace: None,
        // The monitor is healthy and idle; it can afford the probe.
        probe_system: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn the_last_perf_line_is_the_newest_one() -> Result<()> {
        let text = "  1.0s INFO  [main] t: perf: 60 fps first\n\
                    62.0s INFO  [main] t: hello\n\
                    121.0s INFO  [main] t: perf: 59 fps second\n\
                    122.0s INFO  [main] t: after\n";
        let found = last_perf_line(text);
        assert_eq!(
            found.as_deref().map(|line| line.contains("second")),
            Some(true),
            "got {found:?}"
        );
        assert!(last_perf_line("nothing here\n").is_none(), "no perf line");
        Ok(())
    }

    #[test]
    fn the_report_carries_the_log_tail_the_perf_line_and_the_context() -> Result<()> {
        let log = "a\nb\n  5.0s INFO  [main] t: perf: 60 fps\nc\nd\n";
        let report = report(
            vec![("scene.name".to_string(), "cathedral".to_string())],
            Path::new("/logs/session.log"),
            Some(log),
            3,
            None,
        );
        let text = report.render();
        for needle in [
            "kind:    unexplained exit",
            "no goodbye",
            "last perf line: ",
            "perf: 60 fps",
            "scene.name",
            "cathedral",
            "/logs/session.log",
        ] {
            assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
        }
        assert_eq!(report.log.len(), 3, "the tail is cut to three lines");
        Ok(())
    }
}

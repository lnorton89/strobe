// ============================================================================
// Module:       xtask::perfrun
// Description:  `cargo xtask perfrun`: plays a fixed playlist in the app for
//               a minute or more with its diagnostics in a scratch folder,
//               reads the `perf:` lines out of its log, and fails when the
//               share of missed refreshes passes a limit.
//
// Dependencies: anyhow, clap, std::process; strobe-app's binary (built here)
// ============================================================================

//! `cargo xtask perfrun [--seconds N] [--limit PERCENT] [-- strobe args]`
//! (backlog G-16, D933).
//!
//! `strobe-bench` times scenes, not the app: nothing in it covers the
//! control window, sharing and a playlist together, or the swap and the
//! compositor. This plays `playlists/perfrun.toml` (six scenes, twelve
//! seconds each, crossfaded) in the real app with the output shown, a
//! synthetic audio source and `STROBE_DIAG_DIR` pointing at a scratch
//! folder, so the owner's settings, logs and resume position are untouched.
//! The app logs a `perf:` line once a minute (D206); the run is long enough
//! for at least one, they are read from the session log, and the report
//! gives their totals.
//!
//! Run it at the machine, with the output window able to come to the front:
//! a window the system keeps behind others, or a locked desktop, slows the
//! app to 30 frames a second by design and the run then reports nearly every
//! refresh missed (LIGHTNING, 2026-12-18, from an unattended session: 29.1
//! fps, 101% of frames missed; the numbers were parsed and judged correctly).
//!
//! It exits non-zero when the share of missed refreshes, weighted by each
//! line's frames, is over `--limit` (2 percent by default), or when no
//! `perf:` line arrived. The limit is the project's: a 60 Hz projector that
//! misses one refresh in fifty is visibly rough on a long cross-fade, and a
//! healthy machine measures well under half a percent (hardware/T480.md,
//! hardware/AMD.md).

use anyhow::{Context as _, Result, bail};
use clap::Args as ClapArgs;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Options for `cargo xtask perfrun`.
#[derive(ClapArgs, Debug)]
pub(crate) struct Args {
    /// The cargo profile to build and run the app in. `release-fast` is
    /// optimised and incremental (D487); `release` is the shipped build.
    #[arg(long, default_value = "release-fast")]
    profile: String,
    /// How long to play. At least 70, because the app writes its `perf:`
    /// line once a minute.
    #[arg(long, default_value_t = 75, value_parser = clap::value_parser!(u64).range(70..))]
    seconds: u64,
    /// The most missed refreshes allowed, as a percentage of frames.
    #[arg(long, default_value_t = DEFAULT_LIMIT)]
    limit: f64,
    /// The library folder.
    #[arg(long, default_value = "scenes")]
    library: PathBuf,
    /// The playlist to play.
    #[arg(long, default_value = "playlists/perfrun.toml")]
    playlist: PathBuf,
    /// Where the scratch diagnostics folder and `report.md` go.
    #[arg(long, default_value = "target/perfrun")]
    out: PathBuf,
    /// More arguments for the app, such as `--gl angle-d3d11` or
    /// `--render-scale 0.5`.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    extra: Vec<String>,
}

/// The default limit on missed refreshes, percent of frames.
const DEFAULT_LIMIT: f64 = 2.0;

/// One `perf:` line's numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PerfLine {
    pub fps: f64,
    pub span_s: f64,
    pub missed: u64,
    pub miss_percent: f64,
    pub late: u64,
    pub frames: u64,
    pub worst_gap_ms: f64,
}

/// The number after `before` in `text` and what follows it, as `f64`.
fn number_after(text: &str, before: &str) -> Option<f64> {
    let rest = text.split(before).nth(1)?;
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    rest.get(..end)?.parse().ok()
}

/// The number just before `after` in `text`, scanning back from it.
fn number_before(text: &str, after: &str) -> Option<f64> {
    let head = text.split(after).next()?;
    let start = head
        .rfind(|c: char| !(c.is_ascii_digit() || c == '.'))
        .map_or(0, |i| i + 1);
    head.get(start..)?.parse().ok()
}

/// A `perf:` line in the form `stats::PerfWindow::line` writes, wherever it
/// sits in the log's line, or `None` for any other line.
pub(crate) fn parse_line(line: &str) -> Option<PerfLine> {
    let text = line.split("perf: ").nth(1)?;
    let fps = number_before(text, " fps over")?;
    let span_s = number_after(text, "fps over ")?;
    let missed = number_after(text, "missed ")?;
    let miss_percent = number_after(text, "refreshes (")?;
    let late = number_after(text, "), ")?;
    let frames = number_after(text, " late of ")?;
    let worst_gap_ms = number_after(text, "worst gap ")?;
    Some(PerfLine {
        fps,
        span_s,
        missed: missed as u64,
        miss_percent,
        late: late as u64,
        frames: frames as u64,
        worst_gap_ms,
    })
}

/// A whole run's totals.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Summary {
    pub lines: usize,
    pub frames: u64,
    pub missed: u64,
    pub late: u64,
    /// Missed refreshes as a percentage of frames, each line weighted by
    /// its frames.
    pub miss_percent: f64,
    pub worst_gap_ms: f64,
    /// Frames per second over the whole run.
    pub fps: f64,
}

/// The totals of `lines`, or `None` when there are none.
pub(crate) fn summarise(lines: &[PerfLine]) -> Option<Summary> {
    if lines.is_empty() {
        return None;
    }
    let frames: u64 = lines.iter().map(|l| l.frames).sum();
    let span: f64 = lines.iter().map(|l| l.span_s).sum();
    let weighted: f64 = lines.iter().map(|l| l.miss_percent * l.frames as f64).sum();
    Some(Summary {
        lines: lines.len(),
        frames,
        missed: lines.iter().map(|l| l.missed).sum(),
        late: lines.iter().map(|l| l.late).sum(),
        miss_percent: if frames == 0 {
            0.0
        } else {
            weighted / frames as f64
        },
        worst_gap_ms: lines.iter().map(|l| l.worst_gap_ms).fold(0.0, f64::max),
        fps: if span > 0.0 {
            frames as f64 / span
        } else {
            0.0
        },
    })
}

/// Why the run fails against `limit`, if it does.
pub(crate) fn verdict(summary: Option<&Summary>, limit: f64) -> Option<String> {
    let Some(summary) = summary else {
        return Some("no `perf:` line arrived: the app did not play for a full minute".to_owned());
    };
    if summary.frames == 0 {
        return Some("the `perf:` lines count no frames: nothing was drawn".to_owned());
    }
    (summary.miss_percent > limit).then(|| {
        format!(
            "{:.2}% of frames missed a refresh, over the limit of {limit:.2}%",
            summary.miss_percent
        )
    })
}

/// The `perf:` lines in every session log under `logs`, oldest first.
fn read_lines(logs: &Path) -> Result<(Vec<String>, Vec<PerfLine>)> {
    let mut files: Vec<PathBuf> = fs::read_dir(logs)
        .with_context(|| format!("reading {}", logs.display()))?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    let mut raw = Vec::new();
    let mut parsed = Vec::new();
    for file in files {
        let text =
            fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
        for line in text.lines().filter(|l| l.contains("perf: ")) {
            if let Some(numbers) = parse_line(line) {
                raw.push(line.trim().to_owned());
                parsed.push(numbers);
            }
        }
    }
    Ok((raw, parsed))
}

/// The Markdown report.
fn report(args: &Args, raw: &[String], summary: Option<&Summary>, failure: Option<&str>) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "# perfrun\n");
    let _ = writeln!(
        text,
        "Playlist `{}`, library `{}`, profile `{}`, {} s, limit {:.2}% of frames.\n",
        args.playlist.display(),
        args.library.display(),
        args.profile,
        args.seconds,
        args.limit
    );
    match summary {
        Some(s) => {
            let _ = writeln!(
                text,
                "{} perf line(s): {:.1} fps over {} frames, {} missed refreshes ({:.2}% of \
                 frames), {} late, worst gap {:.1} ms.\n",
                s.lines, s.fps, s.frames, s.missed, s.miss_percent, s.late, s.worst_gap_ms
            );
        }
        None => {
            let _ = writeln!(text, "No `perf:` line.\n");
        }
    }
    match failure {
        Some(why) => {
            let _ = writeln!(text, "**FAIL:** {why}\n");
        }
        None => {
            let _ = writeln!(text, "**PASS**\n");
        }
    }
    let _ = writeln!(text, "```text");
    for line in raw {
        let _ = writeln!(text, "{line}");
    }
    let _ = writeln!(text, "```");
    text
}

/// Builds the app, plays the playlist, and judges the `perf:` lines.
pub(crate) fn run(args: &Args) -> Result<()> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(&cargo)
        .args(["build", "--locked", "--profile", &args.profile])
        .args(["-p", "strobe-app", "--bin", "strobe"])
        .status()
        .context("failed to run cargo")?;
    if !status.success() {
        bail!("building strobe failed ({status})");
    }
    let target =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from);
    // `dev` is the one profile whose folder is not its name.
    let folder = if args.profile == "dev" {
        "debug"
    } else {
        args.profile.as_str()
    };
    let exe = target.join(folder).join(if cfg!(windows) {
        "strobe.exe"
    } else {
        "strobe"
    });
    if !exe.is_file() {
        bail!("{} was not built", exe.display());
    }

    let diag = args.out.join("diag");
    if diag.exists() {
        fs::remove_dir_all(&diag).with_context(|| format!("clearing {}", diag.display()))?;
    }
    fs::create_dir_all(&diag).with_context(|| format!("creating {}", diag.display()))?;
    let diag = diag
        .canonicalize()
        .context("resolving the scratch folder")?;

    println!(
        "playing {} for {} s with diagnostics in {}",
        args.playlist.display(),
        args.seconds,
        diag.display()
    );
    let mut child = Command::new(&exe)
        .env("STROBE_DIAG_DIR", &diag)
        .env("STROBE_LOG", "info")
        .args(["--library"])
        .arg(&args.library)
        .args(["--playlist"])
        .arg(&args.playlist)
        .args(["--no-resume", "--show-output", "--audio", "synthetic"])
        .args(&args.extra)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("starting {}", exe.display()))?;
    let deadline = Instant::now() + Duration::from_secs(args.seconds);
    let mut early = None;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().context("waiting for the app")? {
            early = Some(status);
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    if early.is_none() {
        // The run is over; the app is the one this function started.
        child.kill().context("stopping the app")?;
        child.wait().context("waiting for the app to stop")?;
    }

    let logs = diag.join("logs");
    let (raw, parsed) = read_lines(&logs)?;
    let summary = summarise(&parsed);
    let mut failure = verdict(summary.as_ref(), args.limit);
    if let (Some(status), None) = (early, &failure) {
        failure = Some(format!("the app exited early ({status})"));
    } else if let Some(status) = early {
        failure = Some(format!(
            "{}; the app exited early ({status})",
            failure.unwrap_or_default()
        ));
    }
    let text = report(args, &raw, summary.as_ref(), failure.as_deref());
    fs::write(args.out.join("report.md"), &text)
        .with_context(|| format!("writing {}", args.out.join("report.md").display()))?;
    print!("{text}");
    match failure {
        Some(why) => bail!("perfrun: {why}"),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = "2026-12-18T10:00:00 INFO strobe_app::stats perf: 59.4 fps over 60 s, missed 12 refreshes (0.3% of frames), 4 late of 3564 frames, worst gap 41.2 ms, gpu 3.10 ms, scale 1.00, control 120 redraws 2.10 ms (worst 9.0 ms, 0 unpainted): make-current 0.10, layout 0.30, paint 1.20, swap 0.50 ms";

    #[test]
    fn a_perf_line_is_read_from_the_logs_own_line() -> Result<()> {
        let line = parse_line(LINE).context("the line parses")?;
        assert_eq!(line.frames, 3564, "frames");
        assert_eq!(line.missed, 12, "missed");
        assert_eq!(line.late, 4, "late");
        assert!((line.miss_percent - 0.3).abs() < 1e-9, "share {line:?}");
        assert!((line.worst_gap_ms - 41.2).abs() < 1e-9, "gap {line:?}");
        assert!((line.fps - 59.4).abs() < 1e-9, "fps {line:?}");
        assert!((line.span_s - 60.0).abs() < 1e-9, "span {line:?}");
        assert!(
            parse_line("INFO hitch: a 90 ms frame").is_none(),
            "another line is not a perf line"
        );
        Ok(())
    }

    #[test]
    fn totals_weight_each_line_by_its_frames() -> Result<()> {
        let quiet = PerfLine {
            fps: 60.0,
            span_s: 60.0,
            missed: 0,
            miss_percent: 0.0,
            late: 0,
            frames: 3000,
            worst_gap_ms: 20.0,
        };
        let rough = PerfLine {
            fps: 30.0,
            span_s: 60.0,
            missed: 100,
            miss_percent: 5.0,
            late: 50,
            frames: 1000,
            worst_gap_ms: 90.0,
        };
        let both = summarise(&[quiet, rough]).context("two lines")?;
        assert_eq!(both.frames, 4000, "frames");
        assert!(
            (both.miss_percent - 1.25).abs() < 1e-9,
            "weighted share {both:?}"
        );
        assert!(
            (both.worst_gap_ms - 90.0).abs() < 1e-9,
            "the worst gap is the worst"
        );
        assert!(summarise(&[]).is_none(), "no lines, no summary");
        Ok(())
    }

    #[test]
    fn the_verdict_fails_over_the_limit_and_with_no_line() -> Result<()> {
        let rough = summarise(&[PerfLine {
            fps: 30.0,
            span_s: 60.0,
            missed: 100,
            miss_percent: 5.0,
            late: 50,
            frames: 1000,
            worst_gap_ms: 90.0,
        }])
        .context("one line")?;
        assert!(
            verdict(Some(&rough), 2.0).is_some(),
            "5% is over a 2% limit"
        );
        assert!(
            verdict(Some(&rough), 6.0).is_none(),
            "5% is under a 6% limit"
        );
        assert!(
            verdict(None, 2.0).is_some(),
            "a run with no perf line is not a pass"
        );
        let blank = PerfLine {
            fps: 0.0,
            span_s: 60.0,
            missed: 0,
            miss_percent: 0.0,
            late: 0,
            frames: 0,
            worst_gap_ms: 0.0,
        };
        assert!(
            verdict(summarise(&[blank]).as_ref(), 2.0).is_some(),
            "nor is one that drew nothing, which missed no refresh"
        );
        Ok(())
    }
}

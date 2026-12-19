// ============================================================================
// Module:       strobe_diag::report
// Description:  Renders and writes crash-YYYYMMDD-HHMMSS.txt reports, and
//               claims the shared file stem for a report and its minidump.
//
// Dependencies: strobe_diag::{diag, clock}
// ============================================================================

//! Crash report text and files.
//!
//! One report layout serves both capture paths: the panic hook (which has
//! a backtrace and a message) and the native crash monitor (which has a
//! minidump and the context the crashed process sent before dying). The
//! sections are fixed so a person or an agent can find the log tail or the
//! backtrace by heading.
//!
//! A report and its minidump share a stem, `crash-YYYYMMDD-HHMMSS`, in the
//! crashes directory: `crash-….txt` is for reading, `crash-….dmp` is for a
//! debugger. When two crashes land in the same second the second gets a
//! `-2` suffix rather than overwriting the first.
//!
//! The directory does not grow without bound: [`prune_crashes`] keeps the
//! newest [`KEEP_CRASHES`] pairs, by file modification time (D396). It runs
//! from [`crate::init`] at start-up, never during a show.

use crate::clock::Utc;
use crate::diag;
use crate::rotate;
use std::fmt::Write;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How many crash pairs (`.txt` plus `.dmp`) are kept. A minidump is a few
/// megabytes, and twenty crashes is more history than anyone reads.
pub const KEEP_CRASHES: usize = 20;

/// Crashes that follow each other within this long of the last are one
/// crash loop (a launcher that restarts the app after each death, D450).
const LOOP_GAP: Duration = Duration::from_secs(30 * 60);

/// A run of this many crashes is a loop, and its first one is kept past the
/// limit: it is the causal one, and the rest repeat it (D954).
const LOOP_MIN: usize = 3;

/// Everything a crash report says.
#[derive(Debug, Clone, Default)]
pub struct CrashReport {
    /// What happened, for example `panic` or `native crash (signal 11)`.
    pub kind: String,
    /// One-line summary: the panic message or the exception.
    pub headline: String,
    /// Extra `key: value` facts (location, thread, dump file).
    pub details: Vec<(String, String)>,
    /// The session context.
    pub context: Vec<(String, String)>,
    /// Recent structured failures, already rendered.
    pub failures: Vec<String>,
    /// The log tail, oldest first.
    pub log: Vec<String>,
    /// The captured backtrace, when there is one.
    pub backtrace: Option<String>,
    /// Whether to probe the machine now (safe only in a healthy process).
    pub probe_system: bool,
}

impl CrashReport {
    /// The report as text.
    pub fn render(&self) -> String {
        let mut text = String::new();
        writeln!(text, "STROBE CRASH REPORT").ok();
        writeln!(text, "===================").ok();
        writeln!(text, "kind:    {}", self.kind).ok();
        writeln!(text, "time:    {}", Utc::now().iso()).ok();
        writeln!(text, "summary: {}", self.headline).ok();
        for (key, value) in &self.details {
            writeln!(text, "{key}: {value}").ok();
        }
        text.push('\n');
        if self.probe_system {
            text.push_str(&diag::system_report(&self.context));
        } else {
            text.push_str(&diag::system_report_now(&self.context));
        }

        text.push_str("\nRecent failures\n---------------\n");
        if self.failures.is_empty() {
            text.push_str("  (none)\n");
        }
        for failure in &self.failures {
            for line in failure.lines() {
                writeln!(text, "  {line}").ok();
            }
            text.push('\n');
        }

        writeln!(text, "\nRecent log (last {} entries)", self.log.len()).ok();
        text.push_str("---------------------------\n");
        if self.log.is_empty() {
            text.push_str("  (logger was not running)\n");
        }
        for line in &self.log {
            writeln!(text, "{line}").ok();
        }

        text.push_str("\nBacktrace\n---------\n");
        match &self.backtrace {
            Some(backtrace) => text.push_str(backtrace),
            None => text.push_str("  (see the minidump; native crashes have no Rust backtrace)\n"),
        }
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text
    }
}

/// Claims `crash-YYYYMMDD-HHMMSS` (or `…-2`, `…-3`) so that neither the
/// `.txt` nor the `.dmp` exists yet, creating `dir` if needed. The claim is
/// the report's temporary file, `<stem>.txt.tmp`, created with
/// `create_new`: two crashes in the same second cannot both take a stem,
/// because only one `create_new` of a name succeeds and the other takes the
/// next number. [`write_text`] fills the temporary file and renames it to
/// the `.txt`, so the claim is held until the report is in place and no
/// reader ever sees an empty or half-written `.txt` (R-04). The claim comes
/// before the check for a finished `.txt` or `.dmp`: a writer renames its
/// claim away only after its `.txt` exists, so whoever claims next sees it.
pub fn claim_stem(dir: &Path) -> io::Result<String> {
    claim_named(dir, "crash", "")
}

/// [`claim_stem`] for a report that is not a crash's: `<prefix>-<stamp><suffix>`.
/// A frame-loop stall is `stall-<stamp>` (R-13) and an exit nobody explained
/// is `crash-<stamp>-unexplained` (R-12). Both are pruned with the crashes.
pub fn claim_named(dir: &Path, prefix: &str, suffix: &str) -> io::Result<String> {
    fs::create_dir_all(dir)?;
    let base = format!("{prefix}-{}{suffix}", Utc::now().file_stamp());
    let mut stem = base.clone();
    let mut attempt = 1;
    loop {
        let claim = claim_path(dir, &stem);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&claim)
        {
            Ok(_) => {
                let taken = ["txt", "dmp"]
                    .iter()
                    .any(|extension| dir.join(format!("{stem}.{extension}")).exists());
                if !taken {
                    return Ok(stem);
                }
                // Ours, and of no use: the stem is a finished crash's.
                fs::remove_file(&claim).ok();
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        attempt += 1;
        stem = format!("{base}-{attempt}");
    }
}

/// The claim on `stem`, which is also its report's temporary file.
fn claim_path(dir: &Path, stem: &str) -> PathBuf {
    dir.join(format!("{stem}.txt.{PARTIAL}"))
}

/// Writes `text` to `dir/<stem>.txt`, returning the path. The stem is one
/// [`claim_stem`] gave out, so its temporary file is this writer's own to
/// fill; the text goes in whole, then is renamed into place.
pub fn write_text(dir: &Path, stem: &str, text: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("{stem}.txt"));
    write_through(&claim_path(dir, stem), &path, text.as_bytes())?;
    Ok(path)
}

/// The suffix of a report still being written.
const PARTIAL: &str = "tmp";

/// Replaces an existing report's contents with `bytes` so that a reader
/// sees the old file or the new one, never part of the new one. For a
/// report that is already in place (the monitor adding the dump's name to
/// a panic report); a new one goes through [`write_text`].
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.{PARTIAL}", std::process::id()));
    write_through(&path.with_file_name(name), path, bytes)
}

/// Writes `bytes` to `partial`, flushes it to disk and renames it over
/// `path`. Writing in place let the notifier, an agent or a person opening
/// the folder read a report cut off mid-line, and a crash of the writer
/// left it that way (R-04). A temporary file a writer died with ends in
/// `.tmp`, which [`prune_crashes`] clears.
fn write_through(partial: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    let written = (|| {
        let mut file = fs::File::create(partial)?;
        io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(partial, path)
    })();
    if written.is_err() {
        // The error is what matters; a temporary file left behind is
        // cleared by the next start-up's prune.
        fs::remove_file(partial).ok();
    }
    written
}

/// How old a temporary report must be before a prune removes it: one that
/// young may belong to a monitor still writing it.
const PARTIAL_AGE: std::time::Duration = std::time::Duration::from_secs(60);

/// Deletes all but the newest `keep` crash pairs in `dir`, returning how many
/// files were removed. A pair is every `crash-<stem>.txt` / `.dmp` sharing a
/// stem; its age is that of the member modified last (the monitor appends to
/// the `.txt` after the dump is written). Order is by modification time, not
/// by the timestamp in the name, which a clock that jumped backwards makes
/// wrong (D396). Other files are left alone and a failed delete is skipped.
pub fn prune_crashes(dir: &Path, keep: usize) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut pairs: Vec<(String, SystemTime)> = Vec::new();
    let mut removed = 0;
    for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
        if is_stale_partial(&path) {
            if fs::remove_file(&path).is_ok() {
                removed += 1;
            }
            continue;
        }
        let Some(stem) = crash_stem(&path) else {
            continue;
        };
        let time = rotate::modified(&path);
        match pairs.iter_mut().find(|(known, _)| *known == stem) {
            Some((_, newest)) => *newest = (*newest).max(time),
            None => pairs.push((stem, time)),
        }
    }
    let first_of_loop = loop_start(&pairs);
    for stem in rotate::beyond_newest(pairs, keep) {
        if first_of_loop.as_deref() == Some(stem.as_str()) {
            continue;
        }
        for extension in ["dmp", "txt"] {
            let path = dir.join(format!("{stem}.{extension}"));
            if path.is_file() && fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

/// The stem of the first crash of the newest crash loop: the oldest of the
/// latest run of at least [`LOOP_MIN`] crashes, each within [`LOOP_GAP`] of
/// the one before. A loop's later crashes are echoes of its first, and
/// twenty of them would otherwise evict it (D954).
fn loop_start(pairs: &[(String, SystemTime)]) -> Option<String> {
    let mut sorted: Vec<&(String, SystemTime)> = pairs.iter().collect();
    sorted.sort_by(|(a_stem, a), (b_stem, b)| a.cmp(b).then_with(|| a_stem.cmp(b_stem)));
    let mut run = 1;
    let mut first = sorted.last()?;
    for pair in sorted.iter().rev().skip(1) {
        let gap = first.1.duration_since(pair.1).unwrap_or_default();
        if gap > LOOP_GAP {
            break;
        }
        run += 1;
        first = pair;
    }
    (run >= LOOP_MIN).then(|| first.0.clone())
}

/// The name of the newest report (`.txt`) in `dir`: a crash, a stall or an
/// unexplained exit, by modification time. The start-up notice that the last
/// run ended unexpectedly names it (R-17, D956).
pub fn newest_report(dir: &Path) -> Option<String> {
    fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "txt"))
        .filter(|path| crash_stem(path).is_some())
        .max_by_key(|path| rotate::modified(path))
        .and_then(|path| Some(path.file_name()?.to_str()?.to_string()))
}

/// Whether `path` is a report a writer died before renaming into place,
/// old enough that no writer is still at it.
fn is_stale_partial(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    STEM_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        && path
            .extension()
            .is_some_and(|extension| extension == PARTIAL)
        && SystemTime::now()
            .duration_since(rotate::modified(path))
            .is_ok_and(|age| age >= PARTIAL_AGE)
}

/// What a file in the crashes directory starts with: a crash, or a stall.
const STEM_PREFIXES: [&str; 2] = ["crash-", "stall-"];

/// `crash-…` for a `crash-….txt` or `crash-….dmp` path.
fn crash_stem(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?;
    if extension != "txt" && extension != "dmp" {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    STEM_PREFIXES
        .iter()
        .any(|prefix| stem.starts_with(prefix))
        .then(|| stem.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("strobe-diag-test-{}-{name}", std::process::id()))
    }

    fn sample() -> CrashReport {
        CrashReport {
            kind: "panic".to_string(),
            headline: "index out of bounds".to_string(),
            details: vec![("location".to_string(), "src/player.rs:10:5".to_string())],
            context: vec![("scene.name".to_string(), "09-sdf-cathedral".to_string())],
            failures: vec!["SHADER\nphase=link\nmessage=bad".to_string()],
            log: vec!["   1.000s INFO  [main] t: hello".to_string()],
            backtrace: Some("   0: main\n".to_string()),
            probe_system: false,
        }
    }

    #[test]
    fn the_report_has_every_section_in_order() -> Result<()> {
        let text = sample().render();
        let mut at = 0;
        for heading in [
            "STROBE CRASH REPORT",
            "summary: index out of bounds",
            "location: src/player.rs:10:5",
            "Build",
            "scene.name",
            "Recent failures",
            "SHADER",
            "Recent log (last 1 entries)",
            "hello",
            "Backtrace",
            "0: main",
        ] {
            let found = text[at..].find(heading);
            assert!(
                found.is_some(),
                "`{heading}` missing or out of order in:\n{text}"
            );
            at += found.unwrap_or(0);
        }
        Ok(())
    }

    #[test]
    fn a_native_report_points_at_the_minidump() -> Result<()> {
        let report = CrashReport {
            backtrace: None,
            ..sample()
        };
        assert!(report.render().contains("minidump"), "no minidump pointer");
        Ok(())
    }

    #[test]
    fn a_stall_and_an_unexplained_exit_are_pruned_with_the_crashes() -> Result<()> {
        let dir = scratch("prefixes");
        fs::create_dir_all(&dir)?;
        let stall = claim_named(&dir, "stall", "")?;
        let unexplained = claim_named(&dir, "crash", "-unexplained")?;
        assert!(stall.starts_with("stall-"), "stall stem: {stall}");
        assert!(
            unexplained.ends_with("-unexplained"),
            "unexplained stem: {unexplained}"
        );
        write_text(&dir, &stall, "s")?;
        write_text(&dir, &unexplained, "u")?;
        let removed = prune_crashes(&dir, 1);
        let left = fs::read_dir(&dir)?.count();
        fs::remove_dir_all(&dir).ok();
        assert_eq!(removed, 1, "one of the two goes");
        assert_eq!(left, 1, "one stays");
        Ok(())
    }

    #[test]
    fn two_claims_before_either_writes_get_different_stems() -> Result<()> {
        let dir = scratch("claims");
        let first = claim_stem(&dir)?;
        let second = claim_stem(&dir)?;
        fs::remove_dir_all(&dir)?;
        assert_ne!(
            first, second,
            "a claim must hold its stem before anything is written"
        );
        Ok(())
    }

    #[test]
    fn stems_do_not_collide() -> Result<()> {
        let dir = scratch("stems");
        let first = claim_stem(&dir)?;
        write_text(&dir, &first, "one")?;
        let second = claim_stem(&dir)?;
        fs::remove_dir_all(&dir)?;
        assert_ne!(
            first, second,
            "second crash in the same second reused a stem"
        );
        assert!(first.starts_with("crash-"), "stem was {first}");
        Ok(())
    }

    /// No reader sees a report before it is whole: a claimed stem has no
    /// `.txt` until the report is renamed into place (R-04). The empty
    /// placeholder a claim used to be was read as a report by anything
    /// that looked in the folder while the monitor was still writing.
    #[test]
    fn a_claimed_report_is_invisible_until_it_is_whole() -> Result<()> {
        let dir = scratch("atomic");
        let stem = claim_stem(&dir)?;
        let early = dir.join(format!("{stem}.txt")).exists();
        let path = write_text(&dir, &stem, "the whole report\n")?;
        let now = fs::read_to_string(&path)?;
        let left = names(&dir)?;
        fs::remove_dir_all(&dir)?;
        assert!(!early, "an empty report was visible while it was written");
        assert_eq!(now, "the whole report\n", "the path holds the report");
        assert_eq!(left, [format!("{stem}.txt")], "the claim is gone");
        Ok(())
    }

    /// Adding to a report in place wrote under a reader holding it open;
    /// the new text is renamed over it instead. On Unix the reader's handle
    /// keeps the file it opened, so it shows exactly what an in-place write
    /// would have changed under it.
    #[cfg(unix)]
    #[test]
    fn a_replaced_report_is_not_written_under_its_reader() -> Result<()> {
        use std::io::Read as _;
        let dir = scratch("atomic-replace");
        let stem = claim_stem(&dir)?;
        let path = write_text(&dir, &stem, "first\n")?;
        let mut reader = fs::File::open(&path)?;
        replace(&path, b"first\nsecond\n")?;
        let mut seen = String::new();
        reader.read_to_string(&mut seen)?;
        let now = fs::read_to_string(&path)?;
        let left = names(&dir)?;
        fs::remove_dir_all(&dir)?;
        assert_eq!(seen, "first\n", "the open report changed under its reader");
        assert_eq!(now, "first\nsecond\n", "the path holds the new text");
        assert_eq!(left, [format!("{stem}.txt")], "no temporary file is left");
        Ok(())
    }

    #[test]
    fn a_claim_never_takes_a_finished_crashs_stem() -> Result<()> {
        let dir = scratch("claim-finished");
        let first = claim_stem(&dir)?;
        write_text(&dir, &first, "one")?;
        let dumped = claim_stem(&dir)?;
        fs::write(dir.join(format!("{dumped}.dmp")), b"MDMP")?;
        write_text(&dir, &dumped, "two")?;
        let third = claim_stem(&dir)?;
        fs::remove_dir_all(&dir)?;
        assert_ne!(third, first, "a finished report's stem");
        assert_ne!(third, dumped, "a finished dump's stem");
        Ok(())
    }

    #[test]
    fn a_failed_write_keeps_the_old_report_and_leaves_nothing_behind() -> Result<()> {
        let dir = scratch("atomic-fail");
        fs::create_dir_all(&dir)?;
        let report = dir.join("crash-20261010-000000.txt");
        fs::write(&report, "the first version\n")?;
        // A folder where the temporary file would go: creating it fails.
        let mut name = report.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{}.{PARTIAL}", std::process::id()));
        fs::create_dir_all(report.with_file_name(name))?;
        let outcome = replace(&report, b"half");
        let kept = fs::read_to_string(&report)?;
        fs::remove_dir_all(&dir)?;
        assert!(outcome.is_err(), "the write cannot happen");
        assert_eq!(kept, "the first version\n", "the old report is whole");
        Ok(())
    }

    #[test]
    fn a_prune_clears_a_temporary_report_a_dead_writer_left() -> Result<()> {
        let dir = scratch("prune-partial");
        fs::create_dir_all(&dir)?;
        touch(&dir, "crash-20261001-000000.txt.4242.tmp", 600)?;
        touch(&dir, "crash-20261001-000001.txt.4243.tmp", 1)?;
        touch(&dir, "crash-20261001-000002.txt", 10)?;
        let removed = prune_crashes(&dir, KEEP_CRASHES);
        let left = names(&dir)?;
        fs::remove_dir_all(&dir)?;
        assert_eq!(removed, 1, "only the old temporary file: {left:?}");
        assert_eq!(
            left,
            [
                "crash-20261001-000001.txt.4243.tmp",
                "crash-20261001-000002.txt"
            ],
            "a young one may still be written: {left:?}"
        );
        Ok(())
    }

    fn touch(dir: &Path, name: &str, age_seconds: u64) -> Result<()> {
        let path = dir.join(name);
        fs::write(&path, "x")?;
        let when = SystemTime::now() - std::time::Duration::from_secs(age_seconds);
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(when)?;
        Ok(())
    }

    fn names(dir: &Path) -> Result<Vec<String>> {
        let mut names: Vec<String> = fs::read_dir(dir)?
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        names.sort();
        Ok(names)
    }

    #[test]
    fn only_the_newest_crash_pairs_survive_and_pairs_stay_whole() -> Result<()> {
        let dir = scratch("prune-crashes");
        fs::create_dir_all(&dir)?;
        // Thirty pairs, one per minute, the oldest first.
        for index in 0..30_u64 {
            let age = (30 - index) * 60;
            touch(&dir, &format!("crash-20261001-{index:06}.txt"), age)?;
            touch(&dir, &format!("crash-20261001-{index:06}.dmp"), age)?;
        }
        // A panic report has no dump; unrelated files are not ours to touch.
        touch(&dir, "crash-20261001-999999.txt", 1)?;
        touch(&dir, "notes.txt", 100_000)?;
        touch(&dir, "crash-notes.log", 100_000)?;
        let removed = prune_crashes(&dir, KEEP_CRASHES);
        let left = names(&dir)?;
        fs::remove_dir_all(&dir)?;
        // 31 pairs, 20 kept and the first of the loop: ten go, two files each.
        assert_eq!(removed, 20, "ten pairs of two files: {left:?}");
        let crashes = left
            .iter()
            .filter(|name| name.starts_with("crash-2026"))
            .count();
        assert_eq!(crashes, 41, "20 pairs and one lone report: {left:?}");
        assert!(
            left.contains(&"notes.txt".to_string()),
            "unrelated: {left:?}"
        );
        assert!(
            left.contains(&"crash-notes.log".to_string()),
            "not a report: {left:?}"
        );
        for stem in ["crash-20261001-000010", "crash-20261001-000029"] {
            let txt = left.contains(&format!("{stem}.txt"));
            let dmp = left.contains(&format!("{stem}.dmp"));
            let expected = stem.ends_with("29");
            assert_eq!((txt, dmp), (expected, expected), "{stem} in {left:?}");
        }
        Ok(())
    }

    #[test]
    fn the_first_crash_of_a_loop_outlives_the_limit() -> Result<()> {
        let dir = scratch("prune-crashes-loop");
        fs::create_dir_all(&dir)?;
        // An older, unrelated crash a day before; then a loop of twenty-five
        // a minute apart, the first of them the cause.
        touch(&dir, "crash-20261001-aaaaaa.txt", 100_000)?;
        for index in 0..25_u64 {
            touch(
                &dir,
                &format!("crash-20261002-{index:06}.txt"),
                (25 - index) * 60,
            )?;
        }
        prune_crashes(&dir, KEEP_CRASHES);
        let left = names(&dir)?;
        fs::remove_dir_all(&dir)?;
        assert!(
            left.contains(&"crash-20261002-000000.txt".to_string()),
            "the loop's first crash was pruned: {left:?}"
        );
        assert!(
            !left.contains(&"crash-20261002-000001.txt".to_string()),
            "an echo of it outlived the limit: {left:?}"
        );
        assert!(
            !left.contains(&"crash-20261001-aaaaaa.txt".to_string()),
            "the unrelated old one is not protected: {left:?}"
        );
        assert_eq!(
            left.len(),
            KEEP_CRASHES + 1,
            "twenty and the first: {left:?}"
        );
        Ok(())
    }

    #[test]
    fn the_newest_report_is_named_whatever_its_kind() -> Result<()> {
        let dir = scratch("newest-report");
        fs::create_dir_all(&dir)?;
        assert_eq!(newest_report(&dir), None, "an empty folder");
        touch(&dir, "crash-20261001-000001.txt", 500)?;
        touch(&dir, "crash-20261001-000001.dmp", 1)?;
        touch(&dir, "crash-20261001-000002-unexplained.txt", 50)?;
        touch(&dir, "notes.txt", 1)?;
        let newest = newest_report(&dir);
        fs::remove_dir_all(&dir)?;
        assert_eq!(
            newest.as_deref(),
            Some("crash-20261001-000002-unexplained.txt"),
            "not the dump, not the stranger"
        );
        assert_eq!(newest_report(&scratch("never-made")), None, "no folder");
        Ok(())
    }

    #[test]
    fn two_crashes_are_not_a_loop() -> Result<()> {
        let at = |seconds: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        let pairs = vec![("a".to_string(), at(10)), ("b".to_string(), at(20))];
        assert_eq!(loop_start(&pairs), None, "two is a coincidence");
        let pairs = vec![
            ("a".to_string(), at(10)),
            ("b".to_string(), at(20)),
            ("c".to_string(), at(30)),
        ];
        assert_eq!(loop_start(&pairs), Some("a".to_string()), "three is a loop");
        Ok(())
    }

    #[test]
    fn a_clock_that_went_backwards_does_not_cost_the_newest_crash() -> Result<()> {
        let dir = scratch("prune-crashes-clock");
        fs::create_dir_all(&dir)?;
        // The machine's clock was reset to 2001 for the last two crashes:
        // their names sort first but they are the newest files.
        for index in 0..22_u64 {
            touch(
                &dir,
                &format!("crash-20261001-{index:06}.txt"),
                10_000 - index,
            )?;
        }
        touch(&dir, "crash-20010101-000000.txt", 20)?;
        touch(&dir, "crash-20010101-000100.txt", 10)?;
        prune_crashes(&dir, KEEP_CRASHES);
        let left = names(&dir)?;
        fs::remove_dir_all(&dir)?;
        assert_eq!(left.len(), KEEP_CRASHES, "twenty kept: {left:?}");
        for newest in ["crash-20010101-000000.txt", "crash-20010101-000100.txt"] {
            assert!(
                left.contains(&newest.to_string()),
                "{newest} deleted: {left:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_pair_is_as_new_as_its_newest_member() -> Result<()> {
        let dir = scratch("prune-crashes-pair");
        fs::create_dir_all(&dir)?;
        // The dump is old but the monitor appended to the report later.
        touch(&dir, "crash-a.dmp", 5_000)?;
        touch(&dir, "crash-a.txt", 1)?;
        touch(&dir, "crash-b.txt", 100)?;
        touch(&dir, "crash-b.dmp", 100)?;
        prune_crashes(&dir, 1);
        let left = names(&dir)?;
        fs::remove_dir_all(&dir)?;
        assert_eq!(left, ["crash-a.dmp", "crash-a.txt"], "pair a is the newer");
        Ok(())
    }

    #[test]
    fn pruning_a_missing_directory_is_a_no_op() -> Result<()> {
        assert_eq!(prune_crashes(&scratch("never-made"), 20), 0, "nothing");
        Ok(())
    }
}

// ============================================================================
// Module:       strobe_app::runmarker
// Description:  The run marker: a file written while a scene loads or plays
//               and removed at a clean exit, so the next start knows the
//               last run died and on which scene.
//
// Dependencies: std, log
// ============================================================================

//! Not reopening the scene that killed the last run (R-11).
//!
//! Strobe reopens the last session's scene at launch, and D450's launcher
//! restarts it after a stop. A scene that crashes the process or the GPU
//! driver would therefore crash every start, and the crash-report pruning
//! would in time delete the first, causal dump. The marker breaks the loop:
//!
//! - it is written when a scene starts loading (and names it), and removed
//!   by a clean shutdown, so a file found at the next start means the last
//!   run did not end cleanly;
//! - it counts the unclean exits in a row, so two in a row start Strobe
//!   with no scene at all rather than a third attempt.
//!
//! While a playlist plays, no scene is blamed (D881), but the marker names
//! the cue that was live: `cue=<number>:<scene>`, so the next start's notice
//! says which cue of the playlist the last run died in (D956).
//!
//! The file is `streak=<n>` and `scene=<name>`, with `cue=` when a playlist
//! was playing. A marker that
//! cannot be written is a lost convenience, never a failure to start.
//!
//! ## Two Strobes at once
//!
//! A marker on disk also means "a Strobe is running": a controller beside
//! its host on one machine, a Spout receiver beside its sender, or the icon
//! clicked twice. Read as a death, the second Strobe told its operator that
//! the first had stopped unexpectedly, skipped the scene the first was
//! playing, opened no scene at all the time after, and removed the first's
//! marker when it closed. So the Strobe that owns the marker holds a lock on
//! `run-marker.lock` beside it for as long as it runs; the system lets go
//! of it when the process ends, however it ends. A Strobe that finds the
//! lock held has no past to report and keeps no marker of its own (D1187).

use std::path::{Path, PathBuf};

/// The marker's file name, in the app's data folder (`STROBE_DIAG_DIR`
/// moves it, as it moves the logs and crash reports).
pub const FILE: &str = "run-marker.txt";

/// The file whose lock says a Strobe owns the marker now (D1187).
pub const LOCK_FILE: &str = "run-marker.lock";

/// Unclean exits in a row after which the next start opens no scene.
pub const GIVE_UP_AFTER: u32 = 2;

/// What the last run left behind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Previous {
    /// The scene it was loading or playing when it died, if it died on one.
    pub scene: Option<String>,
    /// Unclean exits in a row, this last one included. Zero after a clean
    /// exit or on a first run.
    pub streak: u32,
    /// The playlist cue that was live when it died, by its number from 1,
    /// and the cue's scene: set while a playlist played, with no `scene`.
    pub cue: Option<(usize, String)>,
    /// The scenes drawn or prepared beside it: any may be the cause as
    /// well, so `scene` is not passed over (D1182).
    pub beside: Vec<String>,
}

impl Previous {
    /// Whether this start should open no scene at all.
    #[must_use]
    pub fn gives_up(&self) -> bool {
        self.streak >= GIVE_UP_AFTER
    }

    /// Whether `name` is the scene the last run died on, or one an earlier
    /// Strobe of a restart chain froze on after a driver reset (R-07, D983).
    #[must_use]
    pub fn died_on(&self, name: &str) -> bool {
        (self.streak > 0 && self.beside.is_empty() && self.scene.as_deref() == Some(name))
            || strobe_diag::restart::is_quarantined(name)
    }
}

/// The marker of this run.
#[derive(Debug)]
pub struct RunMarker {
    path: Option<PathBuf>,
    streak: u32,
    scene: Option<String>,
    cue: Option<(usize, String)>,
    preview: Option<String>,
    coming: Option<String>,
    /// The lock file, held locked while this run owns the marker.
    _lock: Option<std::fs::File>,
}

impl RunMarker {
    /// A marker that writes nothing (a screenshot run, a test).
    #[must_use]
    pub fn off() -> Self {
        Self {
            path: None,
            streak: 0,
            scene: None,
            cue: None,
            preview: None,
            coming: None,
            _lock: None,
        }
    }

    /// Reads what the last run left in `dir`, then marks this run as begun.
    /// With another Strobe running on the same folder there is no last run
    /// to read: the marker is that Strobe's, and this one writes none.
    pub fn open(dir: &Path) -> (Self, Previous) {
        let lock = match lock(dir) {
            Lock::Held(file) => Some(file),
            Lock::Unknown => None,
            Lock::Elsewhere => {
                log::info!(
                    "another Strobe is running on {}; its run marker is left alone",
                    dir.display()
                );
                return (Self::off(), Previous::default());
            }
        };
        let path = dir.join(FILE);
        let previous = match std::fs::read_to_string(&path) {
            Ok(text) => parse(&text),
            Err(_) => Previous::default(),
        };
        strobe_diag::context::set(strobe_diag::context::RUN_MARKER, path.display());
        let marker = Self {
            path: Some(path),
            streak: previous.streak,
            scene: None,
            cue: None,
            preview: None,
            coming: None,
            _lock: lock,
        };
        marker.write();
        (marker, previous)
    }

    /// Notes that scene `name` is loading, and so may be what kills this run.
    pub fn loading(&mut self, name: &str) {
        (self.scene, self.cue) = (Some(name.to_string()), None);
        self.coming = None;
        self.write();
    }

    /// Notes the scene the driver is building behind the one playing, or that
    /// it is given up: a death meanwhile may be either's (D1210).
    pub fn coming(&mut self, name: Option<&str>) {
        if self.coming.as_deref() != name {
            self.coming = name.map(str::to_string);
            self.write();
        }
    }

    /// Notes the scene the preview is drawing, or that it draws none.
    pub fn previewing(&mut self, name: Option<&str>) {
        self.preview = name.map(str::to_string);
        self.write();
    }

    /// Notes the live cue of a playlist: `number` counts from 1. No scene is
    /// blamed, but the next start can say which cue it was.
    pub fn cue(&mut self, number: usize, scene: &str) {
        (self.scene, self.cue) = (None, Some((number, scene.to_string())));
        self.write();
    }

    /// Notes that no single scene is the one to blame (a playlist plays).
    pub fn no_scene(&mut self) {
        (self.scene, self.cue) = (None, None);
        self.write();
    }

    /// Removes the marker: the run ended cleanly.
    pub fn clean_exit(self) {
        if let Some(path) = self.path {
            // Best effort: a marker left behind only costs the next start a
            // skipped scene.
            let _removed = std::fs::remove_file(path);
        }
    }

    fn write(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let mut text = format!(
            "streak={}\nscene={}\n",
            self.streak,
            self.scene.as_deref().unwrap_or("")
        );
        for name in self.preview.iter().chain(&self.coming) {
            text.push_str(&format!("beside={name}\n"));
        }
        if let Some((number, name)) = &self.cue {
            // One line: a newline in a scene's name would end it early.
            text.push_str(&format!(
                "cue={number}:{}\n",
                name.replace(['\r', '\n'], " ")
            ));
        }
        if let Err(error) = std::fs::write(path, text) {
            log::debug!("run marker {}: {error}", path.display());
        }
    }
}

/// Whose the marker in a folder is.
enum Lock {
    /// This process's: the file is held locked until it ends.
    Held(std::fs::File),
    /// Another running Strobe's.
    Elsewhere,
    /// The lock could not be asked for (a folder that cannot be written, a
    /// file system without locks): the marker works as it did without one.
    Unknown,
}

/// Takes the marker's lock in `dir` without waiting.
fn lock(dir: &Path) -> Lock {
    let opened = std::fs::create_dir_all(dir).and_then(|()| {
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(LOCK_FILE))
    });
    let file = match opened {
        Ok(file) => file,
        Err(error) => {
            log::debug!("run marker lock in {}: {error}", dir.display());
            return Lock::Unknown;
        }
    };
    match file.try_lock() {
        Ok(()) => Lock::Held(file),
        Err(std::fs::TryLockError::WouldBlock) => Lock::Elsewhere,
        Err(std::fs::TryLockError::Error(error)) => {
            log::debug!("run marker lock in {}: {error}", dir.display());
            Lock::Unknown
        }
    }
}

/// The sentence that points at a crash report.
#[must_use]
pub fn with_report(text: &str, report: &str) -> String {
    format!(
        "{text} The newest report is {report}; the palette's \"Open crash reports folder\" shows it."
    )
}

/// How long after start-up the notice keeps looking for the dead run's
/// report: the crash monitor writes it after the process is gone, and a
/// launcher can restart Strobe before that (D956).
pub const REPORT_WAIT_SECONDS: f32 = 5.0;

/// How often the folder is looked at while waiting.
const REPORT_LOOK_SECONDS: f32 = 0.25;

/// Waits for the report of the run that died to appear, so the notice can
/// name it. A report already there at start-up is `seen`; only a different
/// newest one counts as the arrival.
#[derive(Debug)]
pub struct ReportWatch {
    base: String,
    seen: Option<String>,
    left: f32,
    since_look: f32,
}

impl ReportWatch {
    /// Watches for a report other than `seen`, for [`REPORT_WAIT_SECONDS`].
    #[must_use]
    pub fn new(base: String, seen: Option<String>) -> Self {
        Self {
            base,
            seen,
            left: REPORT_WAIT_SECONDS,
            since_look: 0.0,
        }
    }

    /// The notice text this watch is for, to tell whether it is still up.
    #[must_use]
    pub fn base(&self) -> &str {
        &self.base
    }

    /// Whether the wait is over.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.left <= 0.0
    }

    /// Advances by `dt` seconds, looking with `newest` at most four times a
    /// second. Returns the notice text with the report named once it
    /// appears; the watch is then finished.
    pub fn poll(&mut self, dt: f32, newest: impl FnOnce() -> Option<String>) -> Option<String> {
        if self.finished() {
            return None;
        }
        self.left -= dt.max(0.0);
        self.since_look += dt.max(0.0);
        if self.since_look < REPORT_LOOK_SECONDS && self.left > 0.0 {
            return None;
        }
        self.since_look = 0.0;
        let found = newest().filter(|name| self.seen.as_ref() != Some(name))?;
        self.left = 0.0;
        Some(with_report(&self.base, &found))
    }
}

/// Reads a marker the last run left: it exists, so that run was unclean.
fn parse(text: &str) -> Previous {
    let mut before = 0_u32;
    let mut scene = None;
    let mut cue = None;
    let mut beside: Vec<String> = Vec::new();
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("streak=") {
            before = value.trim().parse().unwrap_or(0);
        } else if let Some(value) = line.strip_prefix("scene=") {
            let value = value.trim();
            if !value.is_empty() {
                scene = Some(value.to_string());
            }
        } else if let Some(value) = line.strip_prefix("beside=") {
            let name = value.trim().to_string();
            if !name.is_empty() && !beside.contains(&name) {
                beside.push(name);
            }
        } else if let Some(value) = line.strip_prefix("cue=") {
            cue = value.split_once(':').and_then(|(number, name)| {
                Some((number.trim().parse().ok()?, name.trim().to_string()))
            });
        }
    }
    Previous {
        scene,
        cue,
        beside,
        streak: before.saturating_add(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    /// A folder no other test, run or process shares, removed on drop.
    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A leftover in the temp folder is harmless.
            let _removed = std::fs::remove_dir_all(&self.0);
        }
    }

    impl std::ops::Deref for Scratch {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    fn scratch(name: &str) -> Result<Scratch> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.subsec_nanos());
        let dir = std::env::temp_dir().join(format!(
            "strobe-runmarker-{name}-{}-{stamp}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir)?;
        Ok(Scratch(dir))
    }

    #[test]
    fn a_death_while_another_scene_is_built_names_both() -> Result<()> {
        let dir = scratch("coming")?;
        let (mut marker, _) = RunMarker::open(&dir);
        marker.loading("trails");
        marker.coming(Some("rain"));
        drop(marker);
        let (mut marker, next) = RunMarker::open(&dir);
        assert_eq!(next.beside, ["rain"], "the one that was coming");
        assert!(!next.died_on("trails"), "either may have done it");
        marker.coming(Some("rain"));
        marker.loading("rain");
        drop(marker);
        let (_marker, next) = RunMarker::open(&dir);
        assert!(
            next.beside.is_empty() && next.died_on("rain"),
            "once it plays it is the one"
        );
        Ok(())
    }

    #[test]
    fn a_death_with_a_preview_open_spares_the_scene_that_played() -> Result<()> {
        let dir = scratch("preview")?;
        let (mut marker, _) = RunMarker::open(&dir);
        marker.previewing(Some("hangs"));
        marker.loading("trails");
        drop(marker);
        let (mut marker, next) = RunMarker::open(&dir);
        assert_eq!(next.beside, ["hangs"], "named");
        assert_eq!(next.scene.as_deref(), Some("trails"), "beside the scene");
        assert!(!next.died_on("trails"), "which opens again");
        // The next run opens no preview: a death is the scene's then.
        marker.loading("trails");
        drop(marker);
        let (_marker, next) = RunMarker::open(&dir);
        assert!(
            next.beside.is_empty() && next.died_on("trails"),
            "the scene is named with nothing beside it"
        );
        Ok(())
    }

    #[test]
    fn a_clean_exit_leaves_nothing_for_the_next_start() -> Result<()> {
        let dir = scratch("clean")?;
        let (mut marker, first) = RunMarker::open(&dir);
        assert_eq!(first, Previous::default(), "a first run has no past");
        marker.loading("aurora");
        marker.clean_exit();
        let (_marker, second) = RunMarker::open(&dir);
        assert_eq!(second.streak, 0, "the last run ended cleanly");
        assert!(!second.died_on("aurora"), "so nothing is blamed");
        Ok(())
    }

    #[test]
    fn a_run_that_died_names_its_scene_and_two_in_a_row_give_up() -> Result<()> {
        let dir = scratch("died")?;
        let (mut marker, _) = RunMarker::open(&dir);
        marker.loading("aurora");
        // The process dies: nothing is removed, and its lock goes with it.
        drop(marker);
        let (mut marker, second) = RunMarker::open(&dir);
        assert!(second.died_on("aurora"), "the scene it was loading");
        assert!(!second.died_on("other"), "no other scene");
        assert!(!second.gives_up(), "one unclean exit is not yet two");
        marker.loading("glow");
        drop(marker);
        let (_marker, third) = RunMarker::open(&dir);
        assert!(third.gives_up(), "two unclean exits in a row: no scene");
        assert!(third.died_on("glow"), "and the latest scene is named");
        Ok(())
    }

    #[test]
    fn a_second_strobe_is_not_told_the_running_one_died() -> Result<()> {
        let dir = scratch("two")?;
        let (mut host, _) = RunMarker::open(&dir);
        host.loading("aurora");
        // A controller, a Spout receiver or a second click on the icon,
        // while the first Strobe plays.
        let (mut second, seen) = RunMarker::open(&dir);
        assert_eq!(
            seen,
            Previous::default(),
            "the running Strobe did not die, and its scene is not skipped"
        );
        second.loading("glow");
        second.clean_exit();
        let text = std::fs::read_to_string(dir.join(FILE))?;
        assert!(
            text.contains("scene=aurora"),
            "the second neither rewrote nor removed the first's marker: {text}"
        );
        // And a third start, the first still running, opens a scene.
        let (_third, seen) = RunMarker::open(&dir);
        assert!(!seen.gives_up(), "no streak grows while the first runs");
        // When the first does die, the next start is told so.
        drop(host);
        let (_next, seen) = RunMarker::open(&dir);
        assert!(seen.died_on("aurora"), "a real death is still seen");
        Ok(())
    }

    #[test]
    fn a_playlist_death_names_the_cue_and_blames_no_scene() -> Result<()> {
        let dir = scratch("cue")?;
        let (mut marker, _) = RunMarker::open(&dir);
        marker.no_scene();
        marker.cue(3, "aurora");
        drop(marker);
        let (mut marker, second) = RunMarker::open(&dir);
        assert_eq!(
            second.cue,
            Some((3, "aurora".to_string())),
            "the live cue is named"
        );
        assert!(!second.died_on("aurora"), "but no scene is blamed (D881)");
        marker.loading("glow");
        drop(marker);
        let (_marker, third) = RunMarker::open(&dir);
        assert_eq!(third.cue, None, "a later single scene clears the cue");
        Ok(())
    }

    #[test]
    fn a_report_that_arrives_late_updates_the_notice() -> Result<()> {
        let dir = scratch("late-report")?;
        let reports = dir.join("crashes");
        std::fs::create_dir_all(&reports)?;
        let look = || strobe_diag::report::newest_report(&reports);
        let mut watch = ReportWatch::new("It stopped.".to_string(), look());
        assert_eq!(watch.poll(0.3, look), None, "nothing yet");
        // The monitor finishes writing a moment later.
        std::fs::write(reports.join("crash-20261001-000001.txt"), "x")?;
        assert_eq!(watch.poll(0.1, look), None, "not looked at again yet");
        let text = watch.poll(0.3, look);
        assert!(
            text.as_deref().is_some_and(
                |t| t.contains("crash-20261001-000001.txt") && t.starts_with("It stopped.")
            ),
            "the notice names it: {text:?}"
        );
        assert!(watch.finished(), "and the watch is over");
        assert_eq!(watch.poll(0.3, look), None, "nothing more to say");
        Ok(())
    }

    #[test]
    fn a_report_that_never_comes_ends_the_wait_and_an_old_one_is_not_news() -> Result<()> {
        let mut quiet = ReportWatch::new("t".to_string(), None);
        assert_eq!(quiet.poll(REPORT_WAIT_SECONDS + 1.0, || None), None, "none");
        assert!(quiet.finished(), "gave up after the wait");
        let mut old = ReportWatch::new("t".to_string(), Some("crash-a.txt".to_string()));
        let same = || Some("crash-a.txt".to_string());
        assert_eq!(
            old.poll(1.0, same),
            None,
            "the one seen at start-up is not it"
        );
        assert!(!old.finished(), "still waiting");
        Ok(())
    }

    #[test]
    fn an_off_marker_writes_nothing() -> Result<()> {
        let dir = scratch("off")?;
        let mut marker = RunMarker::off();
        marker.loading("aurora");
        assert!(!dir.join(FILE).exists(), "no file");
        Ok(())
    }
}

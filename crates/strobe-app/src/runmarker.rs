// ============================================================================
// Module:       strobe_app::runmarker
// Description:  The run marker: a file written while a scene loads or plays
//               and removed at a clean exit, so the next start knows the
//               last run died and on which scene.
//
// Dependencies: std only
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
//! The file is two lines, `streak=<n>` and `scene=<name>`. A marker that
//! cannot be written is a lost convenience, never a failure to start.

use std::path::{Path, PathBuf};

/// The marker's file name, in the app's data folder (`STROBE_DIAG_DIR`
/// moves it, as it moves the logs and crash reports).
pub const FILE: &str = "run-marker.txt";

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
}

impl Previous {
    /// Whether this start should open no scene at all.
    #[must_use]
    pub fn gives_up(&self) -> bool {
        self.streak >= GIVE_UP_AFTER
    }

    /// Whether `name` is the scene the last run died on.
    #[must_use]
    pub fn died_on(&self, name: &str) -> bool {
        self.streak > 0 && self.scene.as_deref() == Some(name)
    }
}

/// The marker of this run.
#[derive(Debug)]
pub struct RunMarker {
    path: Option<PathBuf>,
    streak: u32,
}

impl RunMarker {
    /// A marker that writes nothing (a screenshot run, a test).
    #[must_use]
    pub fn off() -> Self {
        Self {
            path: None,
            streak: 0,
        }
    }

    /// Reads what the last run left in `dir`, then marks this run as begun.
    pub fn open(dir: &Path) -> (Self, Previous) {
        let path = dir.join(FILE);
        let previous = match std::fs::read_to_string(&path) {
            Ok(text) => parse(&text),
            Err(_) => Previous::default(),
        };
        let marker = Self {
            path: Some(path),
            streak: previous.streak,
        };
        marker.write(None);
        (marker, previous)
    }

    /// Notes that scene `name` is loading, and so may be what kills this run.
    pub fn loading(&self, name: &str) {
        self.write(Some(name));
    }

    /// Notes that no single scene is the one to blame (a playlist plays).
    pub fn no_scene(&self) {
        self.write(None);
    }

    /// Removes the marker: the run ended cleanly.
    pub fn clean_exit(self) {
        if let Some(path) = self.path {
            // Best effort: a marker left behind only costs the next start a
            // skipped scene.
            let _removed = std::fs::remove_file(path);
        }
    }

    fn write(&self, scene: Option<&str>) {
        let Some(path) = &self.path else {
            return;
        };
        let text = format!("streak={}\nscene={}\n", self.streak, scene.unwrap_or(""));
        if let Err(error) = std::fs::write(path, text) {
            log::debug!("run marker {}: {error}", path.display());
        }
    }
}

/// Reads a marker the last run left: it exists, so that run was unclean.
fn parse(text: &str) -> Previous {
    let mut before = 0_u32;
    let mut scene = None;
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("streak=") {
            before = value.trim().parse().unwrap_or(0);
        } else if let Some(value) = line.strip_prefix("scene=") {
            let value = value.trim();
            if !value.is_empty() {
                scene = Some(value.to_string());
            }
        }
    }
    Previous {
        scene,
        streak: before.saturating_add(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn scratch(name: &str) -> Result<PathBuf> {
        let dir =
            std::env::temp_dir().join(format!("strobe-runmarker-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn a_clean_exit_leaves_nothing_for_the_next_start() -> Result<()> {
        let dir = scratch("clean")?;
        let (marker, first) = RunMarker::open(&dir);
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
        let (marker, _) = RunMarker::open(&dir);
        marker.loading("aurora");
        let (marker, second) = RunMarker::open(&dir);
        assert!(second.died_on("aurora"), "the scene it was loading");
        assert!(!second.died_on("other"), "no other scene");
        assert!(!second.gives_up(), "one unclean exit is not yet two");
        marker.loading("glow");
        let (_marker, third) = RunMarker::open(&dir);
        assert!(third.gives_up(), "two unclean exits in a row: no scene");
        assert!(third.died_on("glow"), "and the latest scene is named");
        Ok(())
    }

    #[test]
    fn an_off_marker_writes_nothing() -> Result<()> {
        let dir = scratch("off")?;
        let marker = RunMarker::off();
        marker.loading("aurora");
        assert!(!dir.join(FILE).exists(), "no file");
        Ok(())
    }
}

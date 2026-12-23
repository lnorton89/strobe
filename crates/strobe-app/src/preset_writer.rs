// ============================================================================
// Module:       strobe_app::preset_writer
// Description:  Writing, deleting and renaming preset files on a thread of
//               their own, in the order asked, with each one's outcome
//               handed back for the operator to be told.
//
// Dependencies: crate::worker; strobe-scene (preset)
// ============================================================================

//! Preset files without a wait on the disk (D1213, backlog C-17).
//!
//! A preset is saved while a show plays, and its write is flushed to the
//! disk before it is renamed into place (D912), which is a wait of
//! milliseconds on an SSD and of a seek or more on a spinning disk. The
//! frame loop does not wait for it: the session already holds every preset
//! in memory, so a save, a delete or a rename is applied there at once, and
//! the file is brought up to date here, on one thread, in the order asked.
//!
//! - **Seen at once.** The app reads presets from the session, never from
//!   the folder, while a scene plays. A scene that is loaded reads the
//!   folder, so every read of one calls [`settle`] first: a scene saved and
//!   reopened straight away finds its file.
//! - **A quit straight after.** [`settle`] at exit waits for what is queued.
//! - **Order.** One thread, first in first out.
//! - **A failure** comes back from [`poll`] as a [`Done`] whose outcome is an
//!   error, which the app says and records as it did when the write was made
//!   on the spot.

use crate::worker::Worker;
use std::path::PathBuf;
use std::sync::OnceLock;
use strobe_scene::preset::{self, Preset};

/// What was asked for, and how it went: the error is the words to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Done {
    /// A preset of `scene` was written, to the path given.
    Saved {
        scene: String,
        name: String,
        outcome: Result<PathBuf, String>,
    },
    /// A preset's file was removed.
    Deleted {
        name: String,
        outcome: Result<(), String>,
    },
    /// A preset's file was renamed.
    Renamed {
        from: String,
        to: String,
        outcome: Result<(), String>,
    },
}

/// The one writer of preset files in the process.
fn writer() -> &'static Worker<Done> {
    static WRITER: OnceLock<Worker<Done>> = OnceLock::new();
    WRITER.get_or_init(|| Worker::new("preset-writer"))
}

/// Writes `captured` into the scene folder `dir`, after everything asked
/// before it.
pub(crate) fn save(dir: PathBuf, scene: String, captured: Preset) {
    writer().submit(move || Done::Saved {
        outcome: preset::save(&dir, &captured).map_err(|error| error.to_string()),
        scene,
        name: captured.name,
    });
}

/// Deletes preset `name`'s file in the scene folder `dir`.
pub(crate) fn delete(dir: PathBuf, name: String) {
    writer().submit(move || Done::Deleted {
        outcome: preset::delete(&dir, &name).map_err(|error| error.to_string()),
        name,
    });
}

/// Renames preset `from`'s file in the scene folder `dir` to `to`.
pub(crate) fn rename(dir: PathBuf, from: String, to: String) {
    writer().submit(move || Done::Renamed {
        outcome: preset::rename(&dir, &from, &to)
            .map(|_| ())
            .map_err(|error| error.to_string()),
        from,
        to,
    });
}

/// The outcome of something asked for that has finished, oldest first.
/// Never waits.
pub(crate) fn poll() -> Option<Done> {
    writer().poll()
}

/// Waits until every preset file asked for so far is as asked. Called
/// before a scene's presets are read from its folder, and at exit.
pub(crate) fn settle() {
    writer().settle();
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    /// A scene folder of this test's own, removed when it is dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Result<Self> {
            let dir = std::env::temp_dir()
                .join(format!("strobe-preset-writer-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir)?;
            Ok(Self(dir))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn named(name: &str, blackout: bool) -> Preset {
        let mut preset = Preset {
            name: name.to_owned(),
            ..Preset::default()
        };
        let lit = if blackout { 0.0 } else { 1.0 };
        preset
            .scene
            .insert("lit".to_owned(), preset::Value::One(lit));
        preset
    }

    /// The outcomes that are back for presets called `name`, in order. The
    /// writer is the process's, so other tests' outcomes are left out.
    fn outcomes(name: &str) -> Vec<Done> {
        std::iter::from_fn(poll)
            .filter(|done| match done {
                Done::Saved { name: of, .. } | Done::Deleted { name: of, .. } => of == name,
                Done::Renamed { from, .. } => from == name,
            })
            .collect()
    }

    fn what_was_asked_is_on_the_disk_in_the_order_asked_once_settled() -> Result<()> {
        let scene = Scratch::new("order")?;
        let dir = scene.0.clone();
        // A save, a delete, and a second save of the same name: the last
        // one is what the folder holds, whatever the disk's speed.
        save(dir.clone(), "Scene".to_owned(), named("look-order", true));
        delete(dir.clone(), "look-order".to_owned());
        save(dir.clone(), "Scene".to_owned(), named("look-order", false));
        rename(dir.clone(), "look-order".to_owned(), "look-kept".to_owned());
        settle();
        let (found, problems) = preset::load_all(&dir);
        assert!(problems.is_empty(), "every file reads: {problems:?}");
        let found: Vec<_> = found
            .iter()
            .map(|(name, preset)| (name.as_str(), preset.name.as_str(), &preset.scene))
            .collect();
        assert_eq!(
            found,
            vec![("look-kept", "look-kept", &named("", false).scene)],
            "the second save, under its new name"
        );
        let back = outcomes("look-order");
        assert_eq!(back.len(), 4, "each has its outcome: {back:?}");
        assert!(
            back.iter().all(|done| match done {
                Done::Saved { outcome, .. } => outcome.is_ok(),
                Done::Deleted { outcome, .. } | Done::Renamed { outcome, .. } => outcome.is_ok(),
            }),
            "and each went well: {back:?}"
        );
        Ok(())
    }

    fn a_write_that_fails_comes_back_with_its_reason() -> Result<()> {
        let scene = Scratch::new("fails")?;
        // A file where the presets folder would be: nothing can be written.
        std::fs::write(scene.0.join(preset::DIR), "in the way")?;
        save(
            scene.0.clone(),
            "Scene".to_owned(),
            named("look-fails", false),
        );
        delete(scene.0.clone(), "look-fails".to_owned());
        settle();
        let back = outcomes("look-fails");
        assert!(
            matches!(
                back.as_slice(),
                [
                    Done::Saved { scene, outcome: Err(why), .. },
                    Done::Deleted { outcome: Err(_), .. }
                ] if scene == "Scene" && !why.is_empty()
            ),
            "both failures are told, with why: {back:?}"
        );
        Ok(())
    }

    /// One test, because the writer and its outcomes are the process's: two
    /// tests reading the outcomes at once would take each other's.
    #[test]
    fn preset_files_are_written_in_order_off_the_caller_and_failures_come_back() -> Result<()> {
        what_was_asked_is_on_the_disk_in_the_order_asked_once_settled()?;
        a_write_that_fails_comes_back_with_its_reason()
    }
}

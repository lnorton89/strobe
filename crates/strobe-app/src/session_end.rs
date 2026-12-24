// ============================================================================
// Module:       strobe_app::session_end
// Description:  What is kept when Windows shuts down with work unsaved, and
//               the sentence that says so at the next start.
//
// Dependencies: strobe-playlist (Playlist, file); crate::editor (Doc)
// ============================================================================

//! Unsaved work at a shutdown (D1281).
//!
//! A close of the window asks about unsaved work (D1204). The end of the
//! Windows session gives five seconds and nobody to ask, so the work is kept
//! instead, none of it over the person's own files:
//!
//! - the Editor's unsaved text goes to its backups, where Restore backup
//!   finds it;
//! - a playlist's unsaved edits go to its autosave (D943), which is offered
//!   when it is opened;
//! - a playlist that has no file yet gets one in Strobe's data folder, which
//!   the page lists under Recent.
//!
//! [`keep`] leaves a note of it and [`told`] hands it to the next start.

use crate::editor;
use std::path::{Path, PathBuf};
use strobe_playlist::Playlist;

/// The note's file, in the data folder.
const NOTE: &str = "kept-at-shutdown.txt";

/// The playlist on the output at the end.
#[derive(Debug, Clone, Copy)]
pub struct Unsaved<'a> {
    /// The playlist as edited.
    pub playlist: &'a Playlist,
    /// Its file, if it has one.
    pub source: Option<&'a Path>,
}

/// Keeps what is unsaved: `doc`'s edits under `backups` and `playlist`'s in
/// `data` if it has no file (its own autosave is the caller's). Returns the
/// file a playlist without one was given.
pub fn keep(
    data: &Path,
    backups: &Path,
    doc: Option<&editor::Doc>,
    playlist: Option<Unsaved<'_>>,
) -> Option<PathBuf> {
    let mut kept = Vec::new();
    if let Some(doc) = doc
        && doc.keep_unsaved(backups) > 0
    {
        kept.push(format!(
            "{}'s unsaved edits are in the Editor's backups: open it there and press Restore backup.",
            doc.name
        ));
    }
    let mut file = None;
    if let Some(unsaved) = playlist {
        if let Some(source) = unsaved.source {
            kept.push(format!(
                "{} has unsaved edits, offered when you open it.",
                source
                    .file_name()
                    .unwrap_or(source.as_os_str())
                    .to_string_lossy()
            ));
        } else {
            file = keep_playlist(data, unsaved.playlist);
            if let Some(file) = &file {
                kept.push(format!(
                    "The playlist that had no file yet is in {}.",
                    file.display()
                ));
            }
        }
    }
    if !kept.is_empty() {
        let text = format!(
            "Windows closed Strobe with work unsaved. {}",
            kept.join(" ")
        );
        log::warn!("{text}");
        if let Err(error) = std::fs::write(data.join(NOTE), text) {
            log::warn!("the next start cannot say so: {error}");
        }
    }
    file
}

/// Writes `playlist` to a new file in `data`.
fn keep_playlist(data: &Path, playlist: &Playlist) -> Option<PathBuf> {
    /// Names tried before the last is written over.
    const MOST: usize = 50;
    let name = |number: usize| data.join(format!("unsaved playlist {number}.toml"));
    let file = (1..MOST)
        .map(name)
        .find(|file| !file.exists())
        .unwrap_or_else(|| name(MOST));
    match strobe_playlist::file::save(playlist, &file) {
        Ok(()) => Some(file),
        Err(error) => {
            log::warn!("the playlist without a file is lost: {error}");
            None
        }
    }
}

/// What the last run kept when Windows ended it, once.
pub fn told(data: &Path) -> Option<String> {
    let note = data.join(NOTE);
    let text = std::fs::read_to_string(&note).ok()?;
    // Left behind, it would be said again at every start.
    if let Err(error) = std::fs::remove_file(&note) {
        log::warn!("could not remove {}: {error}", note.display());
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context as _, Result};

    #[test]
    fn a_shutdown_keeps_unsaved_work_and_the_next_start_says_where() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "strobe-session-end \u{e9}, & {}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let (data, backups, scene) = (
            root.join("data"),
            root.join("backups"),
            root.join("scenes/demo"),
        );
        std::fs::create_dir_all(&data)?;
        std::fs::create_dir_all(&scene)?;
        std::fs::write(scene.join("main.glsl"), "on disk")?;
        let mut doc = editor::Doc::open(&scene, "demo")?;
        assert_eq!(
            keep(&data, &backups, Some(&doc), None),
            None,
            "nothing unsaved"
        );
        assert_eq!(told(&data), None, "so nothing to say");

        doc.tabs[0].text = "typed".to_owned();
        let playlist = Playlist::new("tonight");
        let unsaved = |source| Unsaved {
            playlist: &playlist,
            source,
        };
        let file = keep(&data, &backups, Some(&doc), Some(unsaved(None)))
            .context("the playlist got a file")?;
        assert_eq!(
            strobe_playlist::file::load(&file)?,
            playlist,
            "whole, and read back"
        );
        assert_eq!(
            editor::latest_backup(&backups, &scene, "main.glsl").as_deref(),
            Some("typed"),
            "the edit is a backup"
        );
        assert_eq!(
            std::fs::read_to_string(scene.join("main.glsl"))?,
            "on disk",
            "and the scene is as it was"
        );
        let said = told(&data).context("a note")?;
        assert!(
            said.contains("demo") && said.contains(&file.display().to_string()),
            "it names both: {said}"
        );
        assert_eq!(told(&data), None, "said once");

        let second = keep(&data, &backups, None, Some(unsaved(None))).context("another")?;
        assert_ne!(second, file, "the first is not written over");
        let own = root.join("set, one.toml");
        assert_eq!(
            keep(&data, &backups, None, Some(unsaved(Some(&own)))),
            None,
            "a playlist with a file has its autosave"
        );
        assert!(
            told(&data).is_some_and(|said| said.contains("set, one.toml")),
            "and is named"
        );
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }
}

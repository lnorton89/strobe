// ============================================================================
// Module:       strobe_app::show::saving
// Description:  Saving a playlist: the file a chosen name means, whether the
//               save dialog's answer is still for the playlist that asked,
//               and the write with what the Playlist page says about it.
//
// Dependencies: strobe_playlist (file); strobe_diag; crate::show (Show,
//               autosave), crate::ui::PlaylistUi
// ============================================================================

//! Save, and Save on a playlist with no file yet (D1154, D1172).
//!
//! The system's save dialog runs on its own thread while the show plays, so
//! its answer comes back to an app that may have moved on. Three things can
//! go wrong between the click and the file, and each has a rule here:
//!
//! - **The name.** A playlist file ends in `.toml`: that is what Open lists
//!   and what a dropped file is recognised by. A name with no ending or
//!   another one gets it added ([`target`]). The dialog asked about replacing
//!   the name it was given, not the longer one, so when the longer one exists
//!   nothing is written and the page says so.
//! - **The playlist.** Another one may have been opened meanwhile, from a
//!   phone or by hand. [`Asked`] remembers which one the dialog was for, and
//!   an answer for another is dropped, in words.
//! - **The write.** A folder that may not be written to, a full disk: the
//!   playlist keeps playing, keeps its edits and stays without a file, so the
//!   next Save asks again.

use super::{Show, autosave};
use crate::ui::PlaylistUi;
use std::path::{Path, PathBuf};
use strobe_diag::failure::{self, Failure, Subsystem};

/// The ending of a playlist file.
const ENDING: &str = "toml";

/// The file to write for the name `chosen` in the save dialog.
///
/// # Errors
///
/// In words for the page, when `.toml` had to be added and that file is
/// already there: nobody was asked about replacing it.
pub fn target(chosen: &Path) -> Result<PathBuf, String> {
    if chosen
        .extension()
        .is_some_and(|ending| ending.eq_ignore_ascii_case(ENDING))
    {
        return Ok(chosen.to_path_buf());
    }
    let mut name = chosen.file_name().map_or_else(
        || std::ffi::OsString::from("playlist"),
        std::ffi::OsStr::to_os_string,
    );
    name.push(".");
    name.push(ENDING);
    let full = chosen.with_file_name(&name);
    if full.exists() {
        return Err(format!(
            "Not saved: {} is already there. Press Save again and choose it by its whole name \
             to replace it, or type another name.",
            full.display()
        ));
    }
    Ok(full)
}

/// Which playlist the open save dialog is for. The app counts the playlists
/// it starts and drops; the count when the dialog opened is kept here.
#[derive(Debug, Default)]
pub struct Asked {
    current: u64,
    asked: Option<u64>,
}

impl Asked {
    /// The playlist was replaced or unloaded.
    pub fn playlist_changed(&mut self) {
        self.current = self.current.wrapping_add(1);
    }

    /// The save dialog opens for the playlist loaded now.
    pub fn open(&mut self) {
        self.asked = Some(self.current);
    }

    /// Whether the dialog's answer is for the playlist loaded now. The
    /// question is over either way.
    pub fn answered(&mut self) -> bool {
        self.asked.take() == Some(self.current)
    }
}

/// Writes `show`'s playlist to `target` and says how it went on the page.
/// On success the file becomes the playlist's own and nothing is unsaved; on
/// a failure nothing about the playlist changes. Playback is not touched
/// either way.
pub fn write(show: &mut Show, page: &mut PlaylistUi, target: &Path) -> bool {
    match strobe_playlist::file::save(show.playlist(), target) {
        Ok(()) => {
            show.set_source(target.to_path_buf());
            show.accept_file();
            page.dirty = false;
            page.external_change = None;
            // The edits are in the file now; the net under them goes.
            page.recovery = None;
            autosave::clear(target);
            // The name: the card under the notice has the whole path, and a
            // long one here lost the end that matters.
            let name = target.file_name().unwrap_or(target.as_os_str());
            page.status = Some((false, format!("Saved {}.", name.to_string_lossy())));
            log::info!("playlist saved to {}", target.display());
            true
        }
        Err(error) => {
            failure::report(
                Failure::new(Subsystem::Playlist, "save")
                    .path(target)
                    .message(&error)
                    .action("the playlist was not written"),
            );
            let next = if show.source().is_some() {
                ""
            } else {
                " Press Save again to choose another place."
            };
            page.status = Some((true, format!("Not saved: {error}.{next}")));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use anyhow::Result;
    use strobe_playlist::{Cue, Playlist, SceneRef, Section};

    /// A folder of the test's own, gone with it.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Result<Self> {
            let dir =
                std::env::temp_dir().join(format!("strobe-saving-{tag}-{}", std::process::id()));
            std::fs::create_dir_all(&dir)?;
            Ok(Self(dir))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A show built by hand: two cues, no file, unsaved.
    fn by_hand(name: &str) -> (Show, PlaylistUi) {
        let mut playlist = Playlist::new(name);
        let mut section = Section::new("Scenes");
        for scene in ["01-a", "02-b"] {
            section
                .cues
                .push(Cue::new(SceneRef::Library(scene.to_string())));
        }
        playlist.sections.push(section);
        let library = Library {
            dir: PathBuf::from("scenes"),
            folders: Vec::new(),
            entries: Vec::new(),
        };
        let page = PlaylistUi {
            dirty: true,
            ..PlaylistUi::default()
        };
        (Show::new(None, playlist, &library, None, None), page)
    }

    fn said(page: &PlaylistUi) -> (bool, &str) {
        page.status
            .as_ref()
            .map_or((false, ""), |(error, text)| (*error, text.as_str()))
    }

    #[test]
    fn a_name_gets_the_ending_a_playlist_has() -> Result<()> {
        let dir = Scratch::new("ending")?;
        for (typed, wanted) in [
            ("friday.toml", "friday.toml"),
            ("friday.TOML", "friday.TOML"),
            ("friday", "friday.toml"),
            ("friday.txt", "friday.txt.toml"),
            ("set v1.2", "set v1.2.toml"),
        ] {
            assert_eq!(
                target(&dir.0.join(typed)),
                Ok(dir.0.join(wanted)),
                "{typed}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_file_nobody_was_asked_about_is_not_replaced() -> Result<()> {
        let dir = Scratch::new("there")?;
        let there = dir.0.join("friday.toml");
        std::fs::write(&there, "keep me")?;
        for typed in ["friday", "friday.toml"] {
            let answer = target(&dir.0.join(typed));
            // By its whole name the dialog has asked, and it is replaced.
            assert_eq!(answer.is_ok(), typed == "friday.toml", "{typed}");
        }
        assert_eq!(std::fs::read_to_string(&there)?, "keep me", "untouched");
        Ok(())
    }

    #[test]
    fn a_save_makes_the_file_the_playlists_own_and_keeps_the_one_it_replaced() -> Result<()> {
        let dir = Scratch::new("own")?;
        let path = dir.0.join("friday.toml");
        std::fs::write(&path, "name = \"old\"\n")?;
        let (mut show, mut page) = by_hand("new");
        let before = (show.phase(), show.rev(), show.rows().len());
        assert!(write(&mut show, &mut page, &path), "{:?}", page.status);
        assert_eq!(show.source(), Some(path.as_path()), "its file");
        assert!(!page.dirty, "nothing unsaved");
        assert_eq!(said(&page), (false, "Saved friday.toml."), "by its name");
        let read = strobe_playlist::file::load(&path)?;
        assert_eq!(read.name, "new", "the new playlist is in the file");
        assert_eq!(read.cue_count(), 2, "with its cues");
        let backup = std::fs::read_to_string(strobe_playlist::file::backup_path(&path))?;
        assert!(backup.contains("old"), "the replaced one is kept: {backup}");
        assert_eq!(
            (show.phase(), show.rev(), show.rows().len()),
            before,
            "a save does not disturb what plays"
        );
        Ok(())
    }

    #[test]
    fn a_place_that_cannot_be_written_leaves_the_playlist_as_it_was() -> Result<()> {
        let dir = Scratch::new("blocked")?;
        // A file where the folder should be: no user may write under it, on
        // any system, an administrator included.
        let blocker = dir.0.join("not-a-folder");
        std::fs::write(&blocker, "")?;
        let (mut show, mut page) = by_hand("new");
        assert!(
            !write(&mut show, &mut page, &blocker.join("friday.toml")),
            "it cannot be written"
        );
        let (error, text) = said(&page);
        assert!(
            error && text.starts_with("Not saved") && text.contains("Press Save again"),
            "said, with the way on: {text}"
        );
        assert!(page.dirty, "still unsaved");
        assert_eq!(show.source(), None, "and still without a file");
        // The next place works.
        assert!(
            write(&mut show, &mut page, &dir.0.join("friday.toml")),
            "{:?}",
            page.status
        );
        Ok(())
    }

    #[test]
    fn an_answer_for_a_playlist_that_is_gone_is_not_written() {
        let mut asked = Asked::default();
        assert!(!asked.answered(), "nobody asked");
        asked.open();
        assert!(asked.answered(), "the same playlist");
        assert!(!asked.answered(), "once");
        asked.open();
        asked.playlist_changed();
        assert!(!asked.answered(), "another was opened meanwhile");
        asked.open();
        assert!(asked.answered(), "a new question is about the new one");
    }
}

// ============================================================================
// Module:       strobe_app::show::autosave
// Description:  Keeping a copy of a playlist's unsaved edits beside its
//               file every thirty seconds, off the frame loop.
//
// Dependencies: strobe-playlist (Playlist, file); std::thread
// ============================================================================

//! The autosave (P-13, D943).
//!
//! Editing a playlist marks it dirty and nothing reaches the disk until
//! Save (D213). This is the net under that: while the playlist is dirty,
//! [`Timer`] says "now" thirty seconds after the edit, and [`write()`] puts
//! the edited playlist in `<file>.autosave.toml` on a thread of its own,
//! because the frame loop does not block on file I/O. A Save, or taking the
//! file's version, clears it ([`clear`]). When the playlist is loaded again
//! and the autosave is newer than the file,
//! `strobe_playlist::file::recoverable` hands it back and the pane offers
//! to recover it.
//!
//! A playlist that has no file yet (one started from picked scenes) has no
//! place to keep the copy; it is not autosaved.

use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use strobe_playlist::Playlist;

/// Seconds a playlist stays dirty before its copy is written.
pub const EVERY: f64 = 30.0;

/// Decides when to write the autosave.
#[derive(Debug, Default)]
pub struct Timer {
    since: f64,
    written: Option<u64>,
}

impl Timer {
    /// Counts `dt` seconds while the playlist is `dirty` and says whether a
    /// write is due: thirty seconds have passed and the playlist (its
    /// revision `rev`) is not what was written last. A clean playlist
    /// resets the timer, so the next edit waits its own thirty seconds.
    pub fn tick(&mut self, dt: f64, dirty: bool, rev: u64) -> bool {
        if !dirty {
            self.since = 0.0;
            self.written = None;
            return false;
        }
        if dt.is_finite() && dt > 0.0 {
            self.since += dt;
        }
        if self.since + 1e-6 < EVERY {
            return false;
        }
        self.since = 0.0;
        if self.written == Some(rev) {
            return false;
        }
        self.written = Some(rev);
        true
    }

    /// Forgets everything, for a different playlist.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Writes `playlist`'s autosave beside `source` on a thread of its own,
/// logging a failure. The handle is for a test; the app lets it go.
pub fn write(playlist: Playlist, source: PathBuf) -> Option<JoinHandle<()>> {
    let asked = asked_now(&source);
    let spawned = std::thread::Builder::new()
        .name("strobe-autosave".to_string())
        .spawn(move || write_if_still_wanted(&playlist, &source, asked));
    match spawned {
        Ok(handle) => Some(handle),
        Err(error) => {
            log::warn!("the autosave writer could not start ({error}); edits are not kept");
            None
        }
    }
}

/// Writes the unsaved edits of `show`, if it is `dirty` and has a file, at
/// once and on this thread: the show is ending, so there is no frame to hold
/// and a restart may come before a thread would have written (D1142).
pub fn keep(show: &super::Show, dirty: bool) {
    let Some(source) = show.source().filter(|_| dirty) else {
        return;
    };
    if let Err(error) = strobe_playlist::file::write_autosave(show.playlist(), source) {
        log::warn!("could not keep the playlist's unsaved edits: {error}");
    }
}

/// How many times each playlist's autosave was cleared, and the lock a copy
/// is written and cleared under. A copy asked for before a Save and written
/// after it would be newer than the saved file, and the next start would
/// offer to recover edits that are in the file already (D1201). One entry a
/// playlist file opened in this run.
static CLEARED: std::sync::Mutex<std::collections::BTreeMap<PathBuf, u64>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// The count of `source`'s clears as a copy is asked for.
fn asked_now(source: &Path) -> u64 {
    CLEARED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(source)
        .copied()
        .unwrap_or(0)
}

/// Writes the copy unless the autosave was cleared since it was asked for
/// (`asked`): what it holds was saved, or thrown away, in the meantime.
fn write_if_still_wanted(playlist: &Playlist, source: &Path, asked: u64) {
    let cleared = CLEARED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if cleared.get(source).copied().unwrap_or(0) != asked {
        log::debug!("the playlist was saved while its autosave waited; no copy is written");
        return;
    }
    if let Err(error) = strobe_playlist::file::write_autosave(playlist, source) {
        log::warn!("could not write the playlist's autosave: {error}");
    }
}

/// Removes the autosave beside `source`. A small file, so no thread; a copy
/// being written at this moment is waited for, and one not yet begun is not
/// written.
pub fn clear(source: &Path) {
    let mut cleared = CLEARED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let count = cleared.entry(source.to_path_buf()).or_insert(0);
    *count = count.wrapping_add(1);
    if let Err(error) = strobe_playlist::file::clear_autosave(source) {
        log::warn!("could not remove the playlist's autosave: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};
    use strobe_playlist::{Cue, SceneRef, Section};

    #[test]
    fn a_write_is_due_thirty_seconds_after_an_edit_and_not_again_until_another() {
        let mut timer = Timer::default();
        let mut due = Vec::new();
        for frame in 0..(100 * 60) {
            // Dirty from the start; a second edit (revision 2) at 60 s.
            let rev = if frame < 60 * 60 { 1 } else { 2 };
            if timer.tick(1.0 / 60.0, true, rev) {
                due.push(frame / 60);
            }
        }
        assert_eq!(
            due,
            vec![29, 89],
            "30 s after the first edit, then not again for the same revision, \
             then 30 s later for the second: {due:?}"
        );
    }

    #[test]
    fn a_copy_asked_for_before_a_save_is_not_written_after_it() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-autolate-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let source = dir.join("show.toml");
        let playlist = Playlist::new("show");
        // The copy is due and its thread is started, but has not run yet
        // when Save writes the file and clears the autosave.
        let asked = asked_now(&source);
        strobe_playlist::file::save(&playlist, &source)?;
        clear(&source);
        write_if_still_wanted(&playlist, &source, asked);
        let left = strobe_playlist::file::autosave_path(&source).exists();
        // A copy asked for after the Save, for a new edit, is written.
        write_if_still_wanted(&playlist, &source, asked_now(&source));
        let later = strobe_playlist::file::autosave_path(&source).exists();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!left, "nothing is left to be offered back as unsaved");
        assert!(later, "the next edit's copy is written as before");
        Ok(())
    }

    #[test]
    fn a_clean_playlist_writes_nothing_and_a_save_restarts_the_wait() {
        let mut timer = Timer::default();
        for _ in 0..(40 * 60) {
            assert!(!timer.tick(1.0 / 60.0, false, 1), "clean");
        }
        let mut waited = 0;
        while !timer.tick(1.0 / 60.0, true, 1) {
            waited += 1;
            assert!(waited < 40 * 60, "it never came due");
        }
        assert!(
            (29 * 60..=30 * 60).contains(&waited),
            "a full thirty seconds after the edit, not since start-up: {waited} frames"
        );
    }

    #[test]
    fn a_show_that_ends_with_unsaved_edits_leaves_them_to_be_recovered() -> Result<()> {
        // Another playlist dropped on the window ten seconds after an edit:
        // the thirty-second timer never came due.
        let dir = std::env::temp_dir().join(format!("strobe-autokeep-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let source = dir.join("show.toml");
        strobe_playlist::file::save(&Playlist::new("show"), &source)?;
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let mut edited = Playlist::new("show");
        let mut section = Section::new("s");
        section.cues.push(Cue::new(SceneRef::Library("b".into())));
        edited.sections.push(section);
        let library = crate::library::Library {
            dir: dir.clone(),
            folders: Vec::new(),
            entries: Vec::new(),
        };
        let show =
            crate::show::Show::new(Some(source.clone()), edited.clone(), &library, None, None);
        keep(&show, false);
        assert!(
            strobe_playlist::file::recoverable(&source).is_none(),
            "nothing unsaved, nothing kept"
        );
        keep(&show, true);
        assert_eq!(
            strobe_playlist::file::recoverable(&source),
            Some(edited),
            "the edits are offered back"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn the_autosave_reads_back_as_the_edited_playlist_and_a_save_clears_it() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-autosave-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let source = dir.join("show.toml");
        let mut playlist = Playlist::new("show");
        let mut section = Section::new("s");
        section.cues.push(Cue::new(SceneRef::Library("a".into())));
        playlist.sections.push(section);
        strobe_playlist::file::save(&playlist, &source)?;
        // The edit, after the file was written (coarse file times).
        std::thread::sleep(std::time::Duration::from_millis(1100));
        if let Some(section) = playlist.sections.first_mut() {
            section.cues.push(Cue::new(SceneRef::Library("b".into())));
        }
        write(playlist.clone(), source.clone())
            .ok_or_else(|| anyhow!("no writer thread"))?
            .join()
            .map_err(|_| anyhow!("the writer panicked"))?;
        // A restart: loading the file finds the edits waiting.
        assert_eq!(
            strobe_playlist::file::recoverable(&source),
            Some(playlist),
            "the recovery offered is the edited playlist"
        );
        clear(&source);
        assert!(
            strobe_playlist::file::recoverable(&source).is_none(),
            "cleared"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}

// ============================================================================
// Module:       strobe_app::picker
// Description:  Native file and folder pickers (Browse buttons), run off the
//               frame loop's thread and polled for their answer.
//
// Dependencies: rfd; std::sync::mpsc, std::thread
// ============================================================================

//! Browse (D470).
//!
//! Every path field (a playlist, a Shadertoy export, a scene folder, a
//! venue trust file) can also be filled from the system's own file or
//! folder dialog, with typed paths and drag-and-drop still working.
//!
//! ## Never on the frame loop
//!
//! A system dialog is modal to the thread that opens it: opened from the
//! frame loop, the output on the projector would stop for as long as the
//! dialog stayed up. So [`Picker::open`] runs it on a thread of its own and
//! returns at once; the app calls [`Picker::poll`] each frame and acts on
//! the answer when it comes. One dialog at a time: Browse is disabled while
//! one is open ([`Picker::busy`]).
//!
//! macOS is the exception, because its panels must be opened on the main
//! thread: there the dialog runs inline and the frame loop waits. Strobe
//! ships for Windows first, and this is stated rather than hidden.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// What a Browse button is for: which dialog, and where the answer goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A playlist file, opened as soon as it is chosen.
    Playlist,
    /// Where a playlist with no file yet is saved (D1154), written as soon
    /// as it is chosen.
    SavePlaylist,
    /// An exported Shadertoy `.json`, imported as soon as it is chosen.
    Shadertoy,
    /// One of the library's other scene folders (D538), added at once.
    SceneFolder,
    /// The watched drop folder (D712), watched at once.
    DropFolder,
    /// A venue trust file (D294), put in the connect form's field.
    TrustFile,
    /// A picture a palette is taken from (D1273), read as soon as it is
    /// chosen.
    PalettePicture,
}

impl Purpose {
    /// The dialog for this purpose, starting in `start` when given.
    fn dialog(self, start: Option<&PathBuf>) -> rfd::FileDialog {
        let mut dialog = rfd::FileDialog::new();
        if let Some(start) = start.and_then(starting_folder) {
            dialog = dialog.set_directory(start);
        }
        match self {
            Self::Playlist => dialog
                .set_title("Open a playlist")
                .add_filter("Strobe playlist", &["toml"]),
            Self::SavePlaylist => dialog
                .set_title("Save the playlist")
                .set_file_name("playlist.toml")
                .add_filter("Strobe playlist", &["toml"]),
            Self::Shadertoy => dialog
                .set_title("Import a Shadertoy export")
                .add_filter("Shadertoy export", &["json"]),
            Self::SceneFolder => dialog.set_title("Choose a scene folder to add to the library"),
            Self::DropFolder => dialog.set_title("Choose a folder to watch for new imports"),
            Self::TrustFile => dialog
                .set_title("Choose the venue trust file")
                .add_filter("Strobe trust file", &["trust"])
                .add_filter("Any file", &["*"]),
            Self::PalettePicture => dialog
                .set_title("Take a palette from a picture")
                .add_filter("Picture", &crate::colour_palettes::PICTURES),
        }
    }

    /// Whether this purpose picks a folder rather than a file.
    const fn folder(self) -> bool {
        match self {
            Self::SceneFolder | Self::DropFolder => true,
            Self::Playlist
            | Self::SavePlaylist
            | Self::Shadertoy
            | Self::TrustFile
            | Self::PalettePicture => false,
        }
    }
}

/// The folder a dialog starts in, in full. Windows' dialog ignores a relative
/// one without a word and opens in Documents (D1172). `None` for a folder
/// that is not there: the system's own choice then.
fn starting_folder(start: &PathBuf) -> Option<PathBuf> {
    start
        .is_dir()
        .then(|| std::path::absolute(start).ok())
        .flatten()
}

/// Shows `purpose`'s dialog and waits for it: a path, or `None` if it was
/// cancelled.
fn ask(purpose: Purpose, start: Option<&PathBuf>) -> Option<PathBuf> {
    let dialog = purpose.dialog(start);
    if purpose == Purpose::SavePlaylist {
        // The system asks before it hands back a file that exists; the name
        // is settled by `show::saving::target`.
        dialog.save_file()
    } else if purpose.folder() {
        dialog.pick_folder()
    } else {
        dialog.pick_file()
    }
}

/// The dialog in progress, if any.
#[derive(Debug, Default)]
pub struct Picker {
    pending: Option<(Purpose, Receiver<Option<PathBuf>>)>,
    /// An answer from an inline dialog (macOS), handed out by the next
    /// poll like a threaded one.
    ready: Option<(Purpose, Option<PathBuf>)>,
}

impl Picker {
    /// Whether a dialog is open now.
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// Opens `purpose`'s dialog, starting in `start`. Returns at once
    /// (except on macOS, see the module docs); does nothing while another
    /// dialog is open.
    pub fn open(&mut self, purpose: Purpose, start: Option<PathBuf>) {
        if self.busy() {
            return;
        }
        if cfg!(target_os = "macos") {
            self.ready = Some((purpose, ask(purpose, start.as_ref())));
            return;
        }
        let (sender, receiver) = channel();
        let spawned = std::thread::Builder::new()
            .name("file picker".to_string())
            .spawn(move || {
                // The app may have stopped listening; nothing to do then.
                let _ = sender.send(ask(purpose, start.as_ref()));
            });
        match spawned {
            Ok(_) => self.pending = Some((purpose, receiver)),
            Err(error) => log::warn!("picker: could not open the dialog: {error}"),
        }
    }

    /// The answer, once the dialog has closed: what it was for and the
    /// path chosen. `None` while it is open, when it was cancelled, and
    /// when no dialog was asked for.
    pub fn poll(&mut self) -> Option<(Purpose, PathBuf)> {
        if let Some((purpose, path)) = self.ready.take() {
            return path.map(|path| (purpose, path));
        }
        let (purpose, receiver) = self.pending.as_ref()?;
        let purpose = *purpose;
        match receiver.try_recv() {
            Ok(answer) => {
                self.pending = None;
                answer.map(|path| (purpose, path))
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                // The dialog's thread ended without answering.
                self.pending = None;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_scene_folder_picks_a_folder() {
        assert!(Purpose::SceneFolder.folder(), "a folder");
        assert!(
            Purpose::DropFolder.folder(),
            "the drop folder is a folder too"
        );
        for purpose in [
            Purpose::Playlist,
            Purpose::SavePlaylist,
            Purpose::Shadertoy,
            Purpose::TrustFile,
            Purpose::PalettePicture,
        ] {
            assert!(!purpose.folder(), "{purpose:?} picks a file");
        }
    }

    #[test]
    fn a_dialog_starts_in_a_whole_path_or_nowhere() {
        // The crate's own folder is where its tests run.
        let found = starting_folder(&PathBuf::from("src"));
        assert!(
            found
                .as_ref()
                .is_some_and(|dir| dir.is_absolute() && dir.is_dir()),
            "a relative folder in full: {found:?}"
        );
        assert_eq!(
            starting_folder(&PathBuf::from("no-such-folder")),
            None,
            "one that is not there is left to the system"
        );
    }

    #[test]
    fn a_picker_with_nothing_open_answers_nothing() {
        let mut picker = Picker::default();
        assert!(!picker.busy(), "nothing open");
        assert_eq!(picker.poll(), None, "no answer");
    }

    #[test]
    fn an_answer_is_handed_out_once_and_frees_the_picker() {
        let (sender, receiver) = channel();
        let mut picker = Picker {
            pending: Some((Purpose::Playlist, receiver)),
            ready: None,
        };
        assert!(picker.busy(), "open");
        assert_eq!(picker.poll(), None, "still open");
        let chosen = PathBuf::from("show.toml");
        let _ = sender.send(Some(chosen.clone()));
        assert_eq!(
            picker.poll(),
            Some((Purpose::Playlist, chosen)),
            "the path, with what it was for"
        );
        assert!(!picker.busy(), "free again");
        assert_eq!(picker.poll(), None, "handed out once");
    }

    #[test]
    fn a_cancelled_or_abandoned_dialog_frees_the_picker() {
        let (sender, receiver) = channel();
        let mut picker = Picker {
            pending: Some((Purpose::Shadertoy, receiver)),
            ready: None,
        };
        let _ = sender.send(None);
        assert_eq!(picker.poll(), None, "cancelled");
        assert!(!picker.busy(), "free after a cancel");
        let (sender, receiver) = channel::<Option<PathBuf>>();
        picker.pending = Some((Purpose::TrustFile, receiver));
        drop(sender);
        assert_eq!(picker.poll(), None, "no answer");
        assert!(!picker.busy(), "free after the thread went away");
    }
}

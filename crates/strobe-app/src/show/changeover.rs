// ============================================================================
// Module:       strobe_app::show::changeover
// Description:  The order in which a staged playlist takes over from the one
//               playing (U-17, D968), as a sequence over a host trait, so a
//               test can drive it without a window or a GPU.
//
// Dependencies: crate::show (Show, resume); strobe_playlist (ResumePoint)
// ============================================================================

//! A playlist opened over one that is playing compiles behind it and takes
//! over when it is ready (U-17). The swap itself is a fixed sequence: the old
//! show ends and saves where it was, the resume point and the saved control
//! targets are read, the new show is installed, and it starts. Nothing in it
//! draws, clears or presents, so the output keeps the old show's last picture
//! until the new show's first frame, which is the new show's and not black.
//!
//! What a test here can show is the order. What the audience would see is
//! checked on real pixels, with this very sequence driven over two real
//! shows, by `a_staged_playlist_is_swapped_in_by_commit_without_a_black_frame`
//! in `tests/show.rs`.
//!
//! [`commit`] is that sequence. [`Host`] is what it asks of the app, one call
//! per step, so [`crate::app::App`]'s `commit_incoming` is a thin call and a
//! test holds the order in a fake host.

use super::Show;
use super::resume::ResumeWriter;
use std::path::Path;
use strobe_playlist::ResumePoint;

/// What the swap asks of the app, in the order [`commit`] asks it.
pub trait Host {
    /// The playlist playing ends: a playlist staged behind it goes too, its
    /// resume position is saved, its state is forgotten. Nothing is drawn.
    fn end_old_show(&mut self);
    /// Where the last run stopped, when resuming is on.
    fn resume_point(&self) -> Option<ResumePoint>;
    /// Loads the control targets the resume file holds, for the scene the
    /// new show resumes in; only when there is a resume point.
    fn load_resume_controls(&mut self, resume: &Option<ResumePoint>);
    /// The writer that saves the new show's position, when resuming is on.
    fn resume_writer(&self) -> Option<ResumeWriter>;
    /// Points the playlist pane at the file now playing.
    fn adopt_playlist_file(&mut self, path: &Path);
    /// No single scene is to blame for a death while a playlist plays.
    fn no_scene(&mut self);
    /// Makes `show` the show, held and compiled and not started.
    fn install(&mut self, show: Show);
    /// Forgets what belonged to the old show: its cue, its clock marks, its
    /// cue cards, a cue import in progress.
    fn reset_show_state(&mut self);
    /// A scene still loading by hand is not wanted any more.
    fn cancel_loading(&mut self);
    /// Starts the installed show at `resume`; its first frame is its own.
    fn start_now(&mut self, resume: Option<ResumePoint>, writer: Option<ResumeWriter>);
    /// Says it in the log and to the performer.
    fn announce(&mut self, name: &str);
}

/// The staged playlist `show`, from `path`, is ready: the old show ends and
/// the new one starts.
pub fn commit<H: Host>(host: &mut H, show: Show, path: &Path) {
    host.end_old_show();
    let resume = host.resume_point();
    host.load_resume_controls(&resume);
    let writer = host.resume_writer();
    host.adopt_playlist_file(path);
    host.no_scene();
    let name = show.name().to_string();
    host.install(show);
    host.reset_show_state();
    host.cancel_loading();
    host.start_now(resume, writer);
    host.announce(&name);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use anyhow::Result;
    use std::cell::RefCell;
    use std::path::PathBuf;
    use strobe_playlist::{Cue, Playlist, SceneRef, Section};

    /// A host that records each call, including the ones that only read.
    struct Fake {
        events: RefCell<Vec<&'static str>>,
        old: Option<Show>,
        installed: Option<Show>,
        staged_behind: bool,
        forgot_cues: bool,
    }

    impl Fake {
        fn new(old: Show) -> Self {
            Self {
                events: RefCell::new(Vec::new()),
                old: Some(old),
                installed: None,
                staged_behind: true,
                forgot_cues: false,
            }
        }

        fn note(&self, event: &'static str) {
            self.events.borrow_mut().push(event);
        }

        fn events(&self) -> Vec<&'static str> {
            self.events.borrow().clone()
        }

        fn position(&self, event: &str) -> Option<usize> {
            self.events.borrow().iter().position(|seen| *seen == event)
        }
    }

    impl Host for Fake {
        fn end_old_show(&mut self) {
            self.staged_behind = false;
            if let Some(mut old) = self.old.take() {
                old.finish();
            }
            self.forgot_cues = true;
            self.note("end old show");
        }
        fn resume_point(&self) -> Option<ResumePoint> {
            self.note("resume point");
            None
        }
        fn load_resume_controls(&mut self, _resume: &Option<ResumePoint>) {
            self.note("load resume controls");
        }
        fn resume_writer(&self) -> Option<ResumeWriter> {
            self.note("resume writer");
            None
        }
        fn adopt_playlist_file(&mut self, _path: &Path) {
            self.note("adopt file");
        }
        fn no_scene(&mut self) {
            self.note("no scene");
        }
        fn install(&mut self, show: Show) {
            self.installed = Some(show);
            self.note("install");
        }
        fn reset_show_state(&mut self) {
            self.note("reset show state");
        }
        fn cancel_loading(&mut self) {
            self.note("cancel loading");
        }
        fn start_now(&mut self, _resume: Option<ResumePoint>, _writer: Option<ResumeWriter>) {
            self.note("start now");
        }
        fn announce(&mut self, _name: &str) {
            self.note("announce");
        }
    }

    fn show_named(name: &str) -> Show {
        let mut playlist = Playlist::new(name);
        let mut section = Section::new("all");
        section
            .cues
            .push(Cue::new(SceneRef::Library("red".to_string())));
        playlist.sections.push(section);
        let library = Library {
            dir: PathBuf::from("no-library"),
            folders: Vec::new(),
            entries: Vec::new(),
        };
        Show::new(None, playlist, &library, None, None)
    }

    #[test]
    fn the_swap_runs_in_one_fixed_order_and_ends_with_the_new_show_started() -> Result<()> {
        let mut host = Fake::new(show_named("old"));
        commit(&mut host, show_named("new"), Path::new("new.synplaylist"));
        assert_eq!(
            host.events(),
            [
                "end old show",
                "resume point",
                "load resume controls",
                "resume writer",
                "adopt file",
                "no scene",
                "install",
                "reset show state",
                "cancel loading",
                "start now",
                "announce"
            ],
            "the old show ends before anything of the new one is set, the new one is installed before its state is reset, and it starts last"
        );
        assert!(host.old.is_none(), "the old show is finished and let go");
        assert_eq!(
            host.installed.as_ref().map(Show::name),
            Some("new"),
            "the staged show is the show"
        );
        assert!(!host.staged_behind, "a playlist staged behind it goes too");
        assert!(
            host.forgot_cues,
            "what belonged to the old show is forgotten"
        );
        Ok(())
    }

    #[test]
    fn nothing_of_the_new_show_is_set_before_the_old_one_ends_and_it_starts_last() -> Result<()> {
        let mut host = Fake::new(show_named("old"));
        commit(&mut host, show_named("new"), Path::new("new.synplaylist"));
        let at = |event: &str| host.position(event);
        assert!(
            at("end old show") < at("install"),
            "the new show is installed only after the old one is gone: {:?}",
            host.events()
        );
        assert!(
            at("install") < at("start now"),
            "and started only once installed: {:?}",
            host.events()
        );
        assert_eq!(
            host.events().last().copied(),
            Some("announce"),
            "the announcement is the last thing"
        );
        Ok(())
    }

    #[test]
    fn a_resume_point_is_read_after_the_old_show_saved_its_own() -> Result<()> {
        // The old show writes where it was when it finishes; the new one
        // resumes from what the file then holds, so the read comes second.
        let mut host = Fake::new(show_named("old"));
        commit(&mut host, show_named("new"), Path::new("new.synplaylist"));
        let end = host.position("end old show");
        let read = host.position("resume point");
        let load = host.position("load resume controls");
        assert!(
            end.is_some() && end < read && read < load,
            "the old show ends (and saves) before the resume point is read, and the controls follow it: {:?}",
            host.events()
        );
        Ok(())
    }
}

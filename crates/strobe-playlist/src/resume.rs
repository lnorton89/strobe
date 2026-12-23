// ============================================================================
// Module:       strobe_playlist::resume
// Description:  The resume point: playlist identity, section, cue, offset and
//               pass as a few lines of TOML, saved atomically.
//
// Dependencies: crate::error, crate::file, crate::model, crate::parse, serde,
//               toml
// ============================================================================

//! Resuming after a restart.
//!
//! The app saves a [`ResumePoint`] every few seconds; after a crash, a power
//! cut or a deliberate restart, [`PlaylistClock::restore`] puts playback
//! back on the same cue at the same offset.
//!
//! The point names the cue by its *authored* position (section index, cue
//! index within the section), not by the timeline's, so a disabled cue added
//! or removed in the file does not shift it. It carries the playlist's
//! [`identity`](crate::resolve::identity) so a point saved for one show is
//! not applied to another: adding, removing or reordering cues changes the
//! identity, and editing a duration does not.
//!
//! The file is TOML, five lines, safe to read by eye (and, when they say
//! something, `extend`, `blackout`, `held`, `scene`, `file`, and `length`
//! with `length_of` after them):
//!
//! ```toml
//! identity = "1d0b8b7d3c5a6f21"
//! section = 1
//! cue = 4
//! pass = 0
//! offset = 37.5
//! ```
//!
//! A key this version does not know is ignored, so a file from a newer one
//! still resumes (D1165). Builds before that refuse a file with a key they do
//! not know and start at the top.
//!
//! The identity is a hex string because TOML integers are signed 64-bit.
//!
//! [`PlaylistClock::restore`]: crate::PlaylistClock::restore

use crate::duration::DurationSpec;
use crate::error::{ParseError, PlaylistError};
use crate::file::write_atomic;
use crate::model::Playlist;
use crate::parse::toml_error;
use serde::Deserialize;
use std::path::Path;

/// Where playback was.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ResumePoint {
    /// The playlist's identity hash when this was saved.
    pub identity: u64,
    /// Authored section index.
    pub section: usize,
    /// Authored cue index inside the section.
    pub cue: usize,
    /// Which pass over the playlist (0 on the first).
    pub pass: u64,
    /// Seconds into the cue.
    pub offset: f64,
    /// Seconds the operator added to the cue with +30 s (negative if cut
    /// short): zero if none (D887).
    pub extend: f64,
    /// Whether the show was blacked out (D890).
    pub blackout: bool,
    /// Whether the cue was held (D890).
    pub held: bool,
    /// [`scene_key`] of the cue's scene, so a resume can find the cue again
    /// in a playlist whose cues changed (D889). `None` in an older file.
    pub scene: Option<u64>,
    /// [`file_key`] of the playlist's file, so a cue is looked for by its
    /// scene only in an edited version of the same playlist and not in
    /// another one that has the scene too (D1142). `None` in an older file
    /// and for a playlist with no file.
    pub file: Option<u64>,
    /// How long the cue was given to run, when the file does not say so in
    /// seconds (D1165). `None` in an older file.
    pub length: Option<SavedLength>,
}

/// The length a cue counted in bars, or drawn at random, was given.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SavedLength {
    /// Seconds, without any extension.
    pub seconds: f64,
    /// [`duration_key`] of the duration as written, so that a cue whose
    /// duration was edited since takes the new one.
    pub written: u64,
}

/// A stable hash of a duration as a file writes it.
pub(crate) fn duration_key(duration: &DurationSpec) -> u64 {
    scene_key(&duration.to_string())
}

/// A stable hash of a playlist file's path, for [`ResumePoint::file`]. The
/// path is made absolute, and its case ignored where the file system does.
pub fn file_key(path: &Path) -> u64 {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let text = full.to_string_lossy();
    if cfg!(windows) {
        scene_key(&text.to_lowercase())
    } else {
        scene_key(&text)
    }
}

/// A stable hash of a scene reference's text (FNV-1a), for finding a cue
/// again by its scene.
pub(crate) fn scene_key(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Why a resume point could not be applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ResumeError {
    /// The point was saved for a different playlist.
    #[error(
        "the resume point belongs to a different playlist ({saved:016x}, this one is {current:016x})"
    )]
    IdentityMismatch {
        /// Identity in the saved point.
        saved: u64,
        /// Identity of the playlist now loaded.
        current: u64,
    },
    /// The saved section and cue are beyond the end of the playlist.
    #[error("the resume point names cue {cue} of section {section}, which no longer exists")]
    CueMissing {
        /// Saved section index.
        section: usize,
        /// Saved cue index.
        cue: usize,
    },
    /// Every cue at or after the point has failed to compile.
    #[error("no playable cue at or after the resume point")]
    NothingPlayable,
}

#[derive(Deserialize)]
struct Raw {
    identity: String,
    section: u32,
    cue: u32,
    #[serde(default)]
    pass: u64,
    #[serde(default)]
    offset: f64,
    #[serde(default)]
    extend: f64,
    #[serde(default)]
    blackout: bool,
    #[serde(default)]
    held: bool,
    #[serde(default)]
    scene: Option<String>,
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    length: Option<f64>,
    #[serde(default)]
    length_of: Option<String>,
}

impl ResumePoint {
    /// The point as TOML text.
    pub fn to_toml(&self) -> String {
        let mut text = format!(
            "identity = \"{:016x}\"\nsection = {}\ncue = {}\npass = {}\noffset = {:?}\n",
            self.identity, self.section, self.cue, self.pass, self.offset
        );
        // Optional keys, written only when they say something.
        if self.extend != 0.0 {
            text.push_str(&format!("extend = {:?}\n", self.extend));
        }
        if self.blackout {
            text.push_str("blackout = true\n");
        }
        if self.held {
            text.push_str("held = true\n");
        }
        if let Some(scene) = self.scene {
            text.push_str(&format!("scene = \"{scene:016x}\"\n"));
        }
        if let Some(file) = self.file {
            text.push_str(&format!("file = \"{file:016x}\"\n"));
        }
        if let Some(length) = self.length {
            text.push_str(&format!(
                "length = {:?}\nlength_of = \"{:016x}\"\n",
                length.seconds, length.written
            ));
        }
        text
    }

    /// Reads a point from TOML text.
    pub fn from_toml(text: &str) -> Result<Self, ParseError> {
        let raw: Raw = toml::from_str(text).map_err(|error| toml_error(text, &error))?;
        let fail = |message: String| ParseError {
            line: 1,
            column: 1,
            message,
            near: String::new(),
        };
        let identity = u64::from_str_radix(raw.identity.trim(), 16).map_err(|_| {
            fail(format!(
                "\"{}\" is not a playlist identity (16 hex digits)",
                raw.identity
            ))
        })?;
        if !(raw.offset.is_finite() && raw.offset >= 0.0) {
            return Err(fail(format!("{} is not an offset in seconds", raw.offset)));
        }
        if !raw.extend.is_finite() {
            return Err(fail(format!(
                "{} is not an extension in seconds",
                raw.extend
            )));
        }
        let key = |text: Option<String>, what: &str| match text {
            Some(text) => u64::from_str_radix(text.trim(), 16)
                .map(Some)
                .map_err(|_| fail(format!("\"{text}\" is not a {what} key (16 hex digits)"))),
            None => Ok(None),
        };
        let scene = key(raw.scene, "scene")?;
        let file = key(raw.file, "file")?;
        if raw.length.is_some_and(|s| !(s.is_finite() && s > 0.0)) {
            return Err(fail("the length is not a number of seconds".to_string()));
        }
        let length = raw
            .length
            .zip(key(raw.length_of, "length")?)
            .map(|(seconds, written)| SavedLength { seconds, written });
        Ok(Self {
            identity,
            section: raw.section as usize,
            cue: raw.cue as usize,
            pass: raw.pass,
            offset: raw.offset,
            extend: raw.extend,
            blackout: raw.blackout,
            held: raw.held,
            scene,
            file,
            length,
        })
    }

    /// This point carried from `old` into `new`, an edited version of the
    /// same playlist (a hot reload, a LIST pane edit), so it still names the
    /// cue it was saved on (D432).
    ///
    /// The authored position alone is not enough: a cue inserted, deleted,
    /// duplicated or moved above the point's cue shifts it, and the
    /// position then names a neighbour. So the cue is looked for by what it
    /// is: unchanged at the same position, the point stays; else the
    /// nearest cue in `new` equal to it in every field (in a section of the
    /// same name first, then by distance) is the one; else the cue itself
    /// was edited or removed, and the point keeps its position, as before.
    /// The offset and the pass are kept.
    #[must_use]
    pub fn follow(self, old: &Playlist, new: &Playlist) -> Self {
        let Some((section_name, live)) = old
            .sections
            .get(self.section)
            .and_then(|section| Some((section.name.as_str(), section.cues.get(self.cue)?)))
        else {
            return self;
        };
        let unchanged = new
            .sections
            .get(self.section)
            .and_then(|section| section.cues.get(self.cue))
            .is_some_and(|cue| cue == live);
        if unchanged {
            return self;
        }
        // An edit to the cue itself moves nothing: every section has as many
        // cues as it had, and one cue fewer is what the live one was. Its
        // twin elsewhere (the same scene with the same settings, twice in a
        // set) is then another cue and not this one moved, and following it
        // would jump the show there and skip what lies between (D1192).
        let twins = |playlist: &Playlist| {
            playlist
                .sections
                .iter()
                .flat_map(|section| &section.cues)
                .filter(|cue| *cue == live)
                .count()
        };
        let same_shape = old.sections.len() == new.sections.len()
            && old
                .sections
                .iter()
                .zip(&new.sections)
                .all(|(before, after)| before.cues.len() == after.cues.len());
        if same_shape && twins(new) < twins(old) {
            return self;
        }
        let nearest = new
            .sections
            .iter()
            .enumerate()
            .flat_map(|(section, authored)| {
                authored
                    .cues
                    .iter()
                    .enumerate()
                    .filter(|(_, cue)| *cue == live)
                    .map(move |(cue, _)| (section, cue, authored.name == section_name))
            })
            .min_by_key(|&(section, cue, same_name)| {
                (
                    !same_name,
                    section.abs_diff(self.section),
                    cue.abs_diff(self.cue),
                )
            });
        match nearest {
            Some((section, cue, _)) => Self {
                section,
                cue,
                ..self
            },
            None => self,
        }
    }

    /// Writes the point to `path`, atomically.
    pub fn save(&self, path: &Path) -> Result<(), PlaylistError> {
        write_atomic(path, &self.to_toml())
    }

    /// Reads a point from `path`.
    pub fn load(path: &Path) -> Result<Self, PlaylistError> {
        let text = std::fs::read_to_string(path).map_err(|source| PlaylistError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(Self::from_toml(&text)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Cue, SceneRef, Section};
    use anyhow::Result;

    fn point() -> ResumePoint {
        ResumePoint {
            identity: 0x1d0b_8b7d_3c5a_6f21,
            section: 1,
            cue: 4,
            pass: 2,
            offset: 37.5,
            ..ResumePoint::default()
        }
    }

    #[test]
    fn a_pass_past_u32_round_trips() -> Result<()> {
        let point = ResumePoint {
            identity: 0x1d0b_8b7d_3c5a_6f21,
            section: 0,
            cue: 0,
            pass: u64::from(u32::MAX) + 7,
            offset: 0.0,
            ..ResumePoint::default()
        };
        let back = ResumePoint::from_toml(&point.to_toml())?;
        assert_eq!(back.pass, point.pass, "the pass written is the pass read");
        Ok(())
    }

    #[test]
    fn the_text_form_is_five_readable_lines_and_round_trips() -> Result<()> {
        let text = point().to_toml();
        assert_eq!(
            text,
            "identity = \"1d0b8b7d3c5a6f21\"\nsection = 1\ncue = 4\npass = 2\noffset = 37.5\n",
            "layout"
        );
        assert_eq!(ResumePoint::from_toml(&text)?, point(), "round trip");
        Ok(())
    }

    #[test]
    fn the_extension_blackout_hold_and_scene_round_trip_as_optional_keys() -> Result<()> {
        let full = ResumePoint {
            extend: 60.0,
            blackout: true,
            held: true,
            scene: Some(0xfeed_beef),
            file: Some(0xcafe),
            length: Some(SavedLength {
                seconds: 85.25,
                written: 0xbeef,
            }),
            ..point()
        };
        let text = full.to_toml();
        assert!(
            text.contains(
                "extend = 60.0\nblackout = true\nheld = true\nscene = \"00000000feedbeef\"\nfile = \"000000000000cafe\"\nlength = 85.25\nlength_of = \"000000000000beef\""
            ),
            "layout: {text}"
        );
        assert_eq!(ResumePoint::from_toml(&text)?, full, "round trip");
        let old =
            "identity = \"1d0b8b7d3c5a6f21\"\nsection = 1\ncue = 4\npass = 2\noffset = 37.5\n";
        assert_eq!(
            ResumePoint::from_toml(old)?,
            point(),
            "a file without the new keys reads as before"
        );
        Ok(())
    }

    #[test]
    fn the_full_identity_range_survives() -> Result<()> {
        for identity in [0, 1, u64::MAX, 0x8000_0000_0000_0000] {
            let original = ResumePoint {
                identity,
                ..point()
            };
            assert_eq!(
                ResumePoint::from_toml(&original.to_toml())?,
                original,
                "identity {identity:x}"
            );
        }
        Ok(())
    }

    #[test]
    fn whole_second_offsets_print_as_floats() -> Result<()> {
        let original = ResumePoint {
            offset: 12.0,
            ..point()
        };
        assert!(
            original.to_toml().contains("offset = 12.0"),
            "a float, not an integer"
        );
        assert_eq!(
            ResumePoint::from_toml(&original.to_toml())?,
            original,
            "and reads back"
        );
        Ok(())
    }

    #[test]
    fn damaged_files_are_errors_not_guesses() {
        for bad in [
            "",
            "identity = \"zz\"\nsection = 0\ncue = 0\n",
            "identity = \"0000000000000001\"\nsection = -1\ncue = 0\n",
            "identity = \"0000000000000001\"\nsection = 0\ncue = 0\noffset = -3.0\n",
            "identity = \"0000000000000001\"\nsection = 0\ncue = 0\nlength = -1.0\nlength_of = \"1\"\n",
            "identity = \"0000000000000001\"\nsection = 0\ncu",
        ] {
            assert!(
                ResumePoint::from_toml(bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn a_key_from_a_newer_strobe_is_ignored_rather_than_fatal() -> Result<()> {
        let text = format!("{}later = 1\n", point().to_toml());
        assert_eq!(ResumePoint::from_toml(&text)?, point(), "the rest is read");
        Ok(())
    }

    /// Sections of cues named by their scenes.
    fn playlist_of(sections: &[(&str, &[&str])]) -> Playlist {
        let mut playlist = Playlist::new("show");
        for (name, scenes) in sections {
            let mut section = Section::new(*name);
            for scene in *scenes {
                section
                    .cues
                    .push(Cue::new(SceneRef::Library((*scene).into())));
            }
            playlist.sections.push(section);
        }
        playlist
    }

    fn at(section: usize, cue: usize) -> ResumePoint {
        ResumePoint {
            section,
            cue,
            ..point()
        }
    }

    fn place(point: ResumePoint) -> (usize, usize) {
        (point.section, point.cue)
    }

    #[test]
    fn a_point_follows_its_cue_when_cues_above_it_move() {
        let old = playlist_of(&[("s", &["a", "b", "c", "d"])]);
        // Playing c, 37.5 s in.
        let live = at(0, 2);
        for (edit, new, expected) in [
            (
                "deleted above",
                playlist_of(&[("s", &["b", "c", "d"])]),
                (0, 1),
            ),
            (
                "inserted above",
                playlist_of(&[("s", &["x", "a", "b", "c", "d"])]),
                (0, 3),
            ),
            (
                "moved up",
                playlist_of(&[("s", &["a", "c", "b", "d"])]),
                (0, 1),
            ),
            (
                "a section added before",
                playlist_of(&[("intro", &["c", "x"]), ("s", &["a", "b", "c", "d"])]),
                (1, 2),
            ),
            (
                "a cue after it changed",
                playlist_of(&[("s", &["a", "b", "c", "x"])]),
                (0, 2),
            ),
        ] {
            let followed = live.follow(&old, &new);
            assert_eq!(place(followed), expected, "{edit}");
            assert_eq!(followed.offset, live.offset, "{edit}: the offset is kept");
        }
    }

    #[test]
    fn an_edit_to_the_live_cue_does_not_send_the_show_to_its_twin() {
        // The same scene twice in a set, with the same settings.
        let old = playlist_of(&[("s", &["a", "b", "a", "c"])]);
        let mut edited = old.clone();
        if let Some(cue) = edited
            .sections
            .first_mut()
            .and_then(|section| section.cues.first_mut())
        {
            cue.preset = Some("full".into());
        }
        assert_eq!(
            place(at(0, 0).follow(&old, &edited)),
            (0, 0),
            "the live cue was given a preset: the show stays on it"
        );
        let rescened = playlist_of(&[("s", &["x", "b", "a", "c"])]);
        assert_eq!(
            place(at(0, 0).follow(&old, &rescened)),
            (0, 0),
            "or another scene"
        );
        // What still follows a twin: the cue moved, by a delete above it.
        let twice = playlist_of(&[("s", &["a", "a", "b"])]);
        let first_gone = playlist_of(&[("s", &["a", "b"])]);
        assert_eq!(
            place(at(0, 1).follow(&twice, &first_gone)),
            (0, 0),
            "the first of two deleted: the second, which was live, is now first"
        );
        let inserted = playlist_of(&[("s", &["x", "a", "b", "a", "c"])]);
        assert_eq!(
            place(at(0, 0).follow(&old, &inserted)),
            (0, 1),
            "a cue inserted above: the nearer of the two"
        );
    }

    #[test]
    fn a_point_on_a_cue_that_was_edited_or_removed_keeps_its_position() {
        let old = playlist_of(&[("s", &["a", "b", "c"])]);
        let mut edited = old.clone();
        if let Some(cue) = edited
            .sections
            .first_mut()
            .and_then(|section| section.cues.get_mut(1))
        {
            cue.preset = Some("full".into());
        }
        assert_eq!(
            place(at(0, 1).follow(&old, &edited)),
            (0, 1),
            "the live cue's own edit"
        );
        let removed = playlist_of(&[("s", &["a", "c"])]);
        assert_eq!(
            place(at(0, 1).follow(&old, &removed)),
            (0, 1),
            "the live cue is gone: its position, which is now the next cue"
        );
        assert_eq!(
            place(at(5, 0).follow(&old, &removed)),
            (5, 0),
            "a point outside the old playlist is left for the restore to refuse"
        );
    }

    #[test]
    fn save_and_load_use_the_filesystem_atomically() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("strobe-playlist-resume-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("playback.toml");
        point().save(&path)?;
        assert_eq!(ResumePoint::load(&path)?, point(), "load after save");
        let replaced = ResumePoint {
            offset: 99.0,
            ..point()
        };
        replaced.save(&path)?;
        assert_eq!(
            ResumePoint::load(&path)?,
            replaced,
            "second save replaces the first"
        );
        let missing = ResumePoint::load(&dir.join("nope.toml"));
        assert!(
            missing.is_err(),
            "a missing file is an error the caller can ignore"
        );
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}

// ============================================================================
// Module:       strobe_app::show::edit
// Description:  Editing a playlist from the LIST pane: one pure function per
//               change to a cue, applied to a copy, by authored position.
//
// Dependencies: strobe-playlist (model)
// ============================================================================

//! Cue edits (backlog U-07, D213).
//!
//! The LIST pane edits the playlist **as authored**: a cue is addressed by
//! its section and its place in that section (`ResolvedCue::section`,
//! `::cue`), not by its place in the timeline, which shuffle and disabled
//! cues make different. [`apply`] takes the playlist and returns a new one,
//! with the position the edited cue now has, or says in one line why the
//! edit cannot be made; the playlist it was given is never half changed.
//!
//! The app hands the result to `Show::replace_playlist`, the same path a
//! reload from the file takes: only scenes new to the show are compiled,
//! and the show keeps its place.
//!
//! An inheritable setting set to `None` is *inherited* again, from the
//! section or the playlist, which is how the pane's "Inherit" works; the
//! file then says nothing about it for that cue. The settings are written
//! by `strobe_playlist::inspect::FieldValue`, the model the card's
//! inheritance inspector reads (D714).

use strobe_playlist::inspect::FieldValue;
use strobe_playlist::{Bank, Cue, DurationSpec, MovesEnd, Playlist, SceneRef, TransitionSpec};

/// Where a cue is, as authored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct At {
    /// The section's index.
    pub section: usize,
    /// The cue's index inside it.
    pub cue: usize,
}

/// One change to one cue.
#[derive(Debug, Clone, PartialEq)]
pub enum CueEdit {
    /// One place earlier in its section.
    MoveUp,
    /// One place later in its section.
    MoveDown,
    /// A copy straight after it.
    Duplicate,
    /// Gone.
    Delete,
    /// A new cue for this scene straight after it, inheriting everything.
    InsertAfter(SceneRef),
    /// Its length, or `None` to inherit.
    SetDuration(Option<DurationSpec>),
    /// How the show arrives at it, or `None` to inherit.
    SetTransition(Option<TransitionSpec>),
    /// The scene preset it loads, or `None` for the scene's own start.
    SetPreset(Option<String>),
    /// The picture or folder it shows behind `syn_Media`, or `None` for the
    /// scene's own (D217).
    SetMedia(Option<String>),
    /// The palette the output is put into, by name; `None` inherits, and
    /// `none` turns one off (D1272).
    SetPalette(Option<String>),
    /// Whether it plays.
    SetEnabled(bool),
    /// Without its recorded control moves (D1300).
    ClearMoves,
    /// Without one control's.
    ClearLane(Bank, String),
    /// What its recorded moves do when they run out.
    SetMovesEnd(MovesEnd),
}

/// `playlist` with `edit` made to the cue at `at`, and where that cue (or,
/// for a delete, its neighbour) now is. `Err` says why not, in one line.
pub fn apply(
    playlist: &Playlist,
    at: At,
    edit: &CueEdit,
) -> Result<(Playlist, Option<At>), String> {
    let mut next = playlist.clone();
    let section = next
        .sections
        .get_mut(at.section)
        .ok_or_else(|| "that cue's section is no longer in the playlist".to_string())?;
    let count = section.cues.len();
    if at.cue >= count {
        return Err("that cue is no longer in the playlist".to_string());
    }
    let same = Some(at);
    let gone = || "that cue is no longer in the playlist".to_string();
    let moved = |cue| Some(At { cue, ..at });
    let landed = match edit {
        CueEdit::MoveUp => {
            if at.cue == 0 {
                return Err("it is already first in its section".to_string());
            }
            section.cues.swap(at.cue, at.cue - 1);
            moved(at.cue - 1)
        }
        CueEdit::MoveDown => {
            if at.cue + 1 >= count {
                return Err("it is already last in its section".to_string());
            }
            section.cues.swap(at.cue, at.cue + 1);
            moved(at.cue + 1)
        }
        CueEdit::Duplicate => {
            let copy = section.cues.get(at.cue).cloned().ok_or_else(gone)?;
            section.cues.insert(at.cue + 1, copy);
            moved(at.cue + 1)
        }
        CueEdit::Delete => {
            section.cues.remove(at.cue);
            match section.cues.len() {
                0 => None,
                left => moved(at.cue.min(left - 1)),
            }
        }
        CueEdit::InsertAfter(scene) => {
            section.cues.insert(at.cue + 1, Cue::new(scene.clone()));
            moved(at.cue + 1)
        }
        CueEdit::SetDuration(duration) => {
            FieldValue::Duration(duration.clone()).write(cue_at(section, at.cue)?);
            same
        }
        CueEdit::SetTransition(transition) => {
            FieldValue::Transition(transition.clone()).write(cue_at(section, at.cue)?);
            same
        }
        CueEdit::SetPreset(preset) => {
            FieldValue::Preset(preset.clone()).write(cue_at(section, at.cue)?);
            same
        }
        CueEdit::SetMedia(media) => {
            FieldValue::Media(
                media
                    .as_deref()
                    .map(|path| crate::trusted::clean_path(path).into()),
            )
            .write(cue_at(section, at.cue)?);
            same
        }
        CueEdit::SetPalette(palette) => {
            FieldValue::Palette(palette.clone()).write(cue_at(section, at.cue)?);
            same
        }
        CueEdit::SetEnabled(enabled) => {
            cue_at(section, at.cue)?.enabled = *enabled;
            same
        }
        CueEdit::ClearMoves => {
            cue_at(section, at.cue)?.moves = None;
            same
        }
        CueEdit::ClearLane(bank, name) => {
            let cue = cue_at(section, at.cue)?;
            if let Some(moves) = cue.moves.as_mut() {
                moves.bank_mut(*bank).remove(name);
            }
            cue.moves = cue.moves.take().filter(|moves| !moves.is_empty());
            same
        }
        CueEdit::SetMovesEnd(end) => {
            if let Some(moves) = cue_at(section, at.cue)?.moves.as_mut() {
                moves.end = *end;
            }
            same
        }
    };
    Ok((next, landed))
}

/// `playlist` with the setting `edit` made to every cue in `ats` (the
/// LIST pane's multi-selection, D230). Only edits that leave every cue
/// where it is can be made to several at once: a length, a transition, a
/// preset, media, or disabling. `Err` says why not, and nothing changes.
pub fn apply_many(playlist: &Playlist, ats: &[At], edit: &CueEdit) -> Result<Playlist, String> {
    match edit {
        CueEdit::SetDuration(_)
        | CueEdit::SetTransition(_)
        | CueEdit::SetPreset(_)
        | CueEdit::SetMedia(_)
        | CueEdit::SetPalette(_)
        | CueEdit::SetEnabled(_)
        | CueEdit::ClearMoves
        | CueEdit::SetMovesEnd(_) => {}
        CueEdit::MoveUp
        | CueEdit::MoveDown
        | CueEdit::Duplicate
        | CueEdit::Delete
        | CueEdit::InsertAfter(_)
        | CueEdit::ClearLane(..) => {
            return Err("that edit is made to one cue at a time".to_string());
        }
    }
    let mut next = playlist.clone();
    for at in ats {
        next = apply(&next, *at, edit)?.0;
    }
    Ok(next)
}

/// Where the cue that was at `anchor` is after `edit` was made to the cue
/// at `edited` (D786), or `None` when the edit deleted it. It is the same
/// cue, followed through the edit, not the same row: a cue inserted,
/// duplicated or deleted above it moves it by one, and a move swaps it with
/// its neighbour. Setting edits move nothing, and an edit in another
/// section leaves it where it was.
pub fn follow(anchor: At, edited: At, edit: &CueEdit) -> Option<At> {
    if anchor.section != edited.section {
        return Some(anchor);
    }
    let (a, e) = (anchor.cue, edited.cue);
    let cue = match edit {
        CueEdit::MoveUp if a == e => a.checked_sub(1)?,
        CueEdit::MoveUp if e > 0 && a == e - 1 => e,
        CueEdit::MoveDown if a == e => a + 1,
        CueEdit::MoveDown if a == e + 1 => e,
        CueEdit::Duplicate | CueEdit::InsertAfter(_) if a > e => a + 1,
        CueEdit::Delete if a == e => return None,
        CueEdit::Delete if a > e => a - 1,
        CueEdit::MoveUp
        | CueEdit::MoveDown
        | CueEdit::Duplicate
        | CueEdit::InsertAfter(_)
        | CueEdit::Delete
        | CueEdit::SetDuration(_)
        | CueEdit::SetTransition(_)
        | CueEdit::SetPreset(_)
        | CueEdit::SetMedia(_)
        | CueEdit::SetPalette(_)
        | CueEdit::SetEnabled(_)
        | CueEdit::ClearMoves
        | CueEdit::ClearLane(..)
        | CueEdit::SetMovesEnd(_) => a,
    };
    Some(At { cue, ..anchor })
}

/// The cue at `index` in `section`.
fn cue_at(section: &mut strobe_playlist::Section, index: usize) -> Result<&mut Cue, String> {
    section
        .cues
        .get_mut(index)
        .ok_or_else(|| "that cue is no longer in the playlist".to_string())
}

/// `playlist` with a cue for each of `names` (library scenes) added after
/// `after`, or after its last cue when `after` is `None`; a playlist with no
/// cue yet gets them in its last section, or a new one. Where the last one
/// landed comes back. One [`CueEdit::InsertAfter`] per scene, so the result
/// is what the same number of single adds would give (U-31).
pub fn insert_scenes(
    playlist: &Playlist,
    after: Option<At>,
    names: &[String],
) -> Result<(Playlist, Option<At>), String> {
    let last = playlist
        .sections
        .iter()
        .enumerate()
        .rev()
        .find_map(|(section, s)| s.cues.len().checked_sub(1).map(|cue| At { section, cue }));
    let mut next = playlist.clone();
    let mut at = after.or(last);
    let mut names = names.iter();
    if at.is_none() {
        // Nothing to go after: the first scene starts a section.
        let Some(first) = names.next() else {
            return Ok((next, None));
        };
        if next.sections.is_empty() {
            next.sections.push(strobe_playlist::Section::new("Scenes"));
        }
        let section = next.sections.len() - 1;
        if let Some(target) = next.sections.get_mut(section) {
            target.cues.push(Cue::new(SceneRef::Library(first.clone())));
        }
        at = Some(At { section, cue: 0 });
    }
    let mut landed = at;
    for name in names {
        let from = landed.ok_or_else(|| "there is no cue to add after".to_string())?;
        let edit = CueEdit::InsertAfter(SceneRef::Library(name.clone()));
        let (edited, now) = apply(&next, from, &edit)?;
        next = edited;
        landed = now;
    }
    Ok((next, landed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};
    use strobe_playlist::Section;

    #[test]
    fn several_scenes_go_in_after_a_cue_or_at_the_end() -> Result<()> {
        let base = playlist();
        let picked = ["x".to_string(), "y".to_string(), "z".to_string()];
        let (after, landed) =
            insert_scenes(&base, Some(at(0, 0)), &picked).map_err(|e| anyhow!(e))?;
        assert_eq!(names(&after, 0), ["a", "x", "y", "z", "b", "c"], "after a");
        assert_eq!(landed, Some(at(0, 3)), "on the last one added");
        let (end, _) = insert_scenes(&base, None, &picked).map_err(|e| anyhow!(e))?;
        assert_eq!(names(&end, 1), ["d", "x", "y", "z"], "at the end");
        assert_eq!(end.cue_count(), base.cue_count() + 3, "N added");
        let (fresh, _) =
            insert_scenes(&Playlist::new("new"), None, &picked).map_err(|e| anyhow!(e))?;
        assert_eq!(names(&fresh, 0), ["x", "y", "z"], "an empty playlist");
        Ok(())
    }

    #[test]
    fn a_cue_is_followed_through_each_edit() {
        let at = |cue| At { section: 0, cue };
        let scene = || SceneRef::Library("x".to_string());
        let cases = [
            (at(2), at(0), CueEdit::Delete, Some(at(1)), "deleted above"),
            (at(2), at(2), CueEdit::Delete, None, "deleted itself"),
            (at(2), at(3), CueEdit::Delete, Some(at(2)), "deleted below"),
            (at(2), at(2), CueEdit::MoveUp, Some(at(1)), "moved up"),
            (at(2), at(3), CueEdit::MoveUp, Some(at(3)), "swapped down"),
            (at(2), at(2), CueEdit::MoveDown, Some(at(3)), "moved down"),
            (at(2), at(1), CueEdit::MoveDown, Some(at(1)), "swapped up"),
            (at(2), at(1), CueEdit::Duplicate, Some(at(3)), "copy above"),
            (at(2), at(2), CueEdit::Duplicate, Some(at(2)), "copy of it"),
            (
                at(2),
                at(1),
                CueEdit::InsertAfter(scene()),
                Some(at(3)),
                "insert above",
            ),
            (
                at(2),
                at(2),
                CueEdit::InsertAfter(scene()),
                Some(at(2)),
                "insert after it",
            ),
            (
                at(2),
                at(0),
                CueEdit::SetEnabled(false),
                Some(at(2)),
                "a setting",
            ),
            (
                at(2),
                At { section: 1, cue: 0 },
                CueEdit::Delete,
                Some(at(2)),
                "another section",
            ),
        ];
        for (anchor, edited, edit, expected, what) in cases {
            assert_eq!(follow(anchor, edited, &edit), expected, "{what}");
        }
    }

    #[test]
    fn an_eighty_cue_show_is_set_up_in_a_handful_of_gestures() -> Result<()> {
        // U-07's acceptance in steps rather than minutes: four hours of 80
        // cues over four sections, every cue given its length, its
        // transition and its preset by three edits to the whole selection
        // (Ctrl+A, then Set on each field), and a bad edit changes nothing.
        let mut show = Playlist::new("four hours");
        for section_index in 0..4 {
            let mut section = Section::new(format!("hour {}", section_index + 1));
            for cue in 0..20 {
                section.cues.push(Cue::new(SceneRef::Library(format!(
                    "scene-{section_index}-{cue}"
                ))));
            }
            show.sections.push(section);
        }
        assert_eq!(show.cue_count(), 80, "an 80-cue show");
        let all: Vec<At> = show
            .sections
            .iter()
            .enumerate()
            .flat_map(|(section, s)| (0..s.cues.len()).map(move |cue| At { section, cue }))
            .collect();
        assert_eq!(all.len(), 80, "Ctrl+A reaches every cue");
        let edits = [
            CueEdit::SetDuration(Some(DurationSpec::Seconds(180.0))),
            CueEdit::SetTransition(Some(TransitionSpec {
                kind: strobe_playlist::TransitionKind::Crossfade,
                duration: DurationSpec::Seconds(4.0),
            })),
            CueEdit::SetPreset(Some("warm".to_string())),
        ];
        let mut authored = show.clone();
        for edit in &edits {
            authored = apply_many(&authored, &all, edit).map_err(|e| anyhow!(e))?;
        }
        let cues: Vec<&Cue> = authored.sections.iter().flat_map(|s| &s.cues).collect();
        assert_eq!(cues.len(), 80, "no cue was lost or added");
        assert!(
            cues.iter().all(
                |cue| cue.settings.duration == Some(DurationSpec::Seconds(180.0))
                    && cue.settings.transition.is_some()
                    && cue.preset.as_deref() == Some("warm")
            ),
            "every cue has all three settings, in three edits"
        );
        let missing = [At { section: 9, cue: 0 }];
        let bad = apply_many(&authored, &missing, &CueEdit::SetPreset(None));
        assert!(
            bad.is_err(),
            "an edit to a cue that is not there is refused"
        );
        assert_eq!(
            authored.cue_count(),
            80,
            "the last valid show is the one still held"
        );
        Ok(())
    }

    fn playlist() -> Playlist {
        let mut playlist = Playlist::new("show");
        let mut one = Section::new("one");
        for name in ["a", "b", "c"] {
            one.cues.push(Cue::new(SceneRef::Library(name.to_string())));
        }
        let mut two = Section::new("two");
        two.cues.push(Cue::new(SceneRef::Library("d".to_string())));
        playlist.sections.push(one);
        playlist.sections.push(two);
        playlist
    }

    fn names(playlist: &Playlist, section: usize) -> Vec<String> {
        playlist
            .sections
            .get(section)
            .map(|s| s.cues.iter().map(|c| c.scene.to_text()).collect())
            .unwrap_or_default()
    }

    fn at(section: usize, cue: usize) -> At {
        At { section, cue }
    }

    #[test]
    fn moves_stay_in_their_section_and_follow_the_cue() -> Result<()> {
        let base = playlist();
        let (up, landed) = apply(&base, at(0, 1), &CueEdit::MoveUp).map_err(|e| anyhow!(e))?;
        assert_eq!(names(&up, 0), ["b", "a", "c"], "b moved up");
        assert_eq!(landed, Some(at(0, 0)), "and the selection follows it");
        assert!(
            apply(&base, at(0, 0), &CueEdit::MoveUp).is_err(),
            "the first cannot go up"
        );
        assert!(
            apply(&base, at(1, 0), &CueEdit::MoveDown).is_err(),
            "the last cannot go down"
        );
        assert_eq!(
            names(&base, 0),
            ["a", "b", "c"],
            "the original is untouched"
        );
        Ok(())
    }

    #[test]
    fn duplicate_insert_and_delete_land_where_expected() -> Result<()> {
        let base = playlist();
        let (dup, landed) = apply(&base, at(0, 0), &CueEdit::Duplicate).map_err(|e| anyhow!(e))?;
        assert_eq!(names(&dup, 0), ["a", "a", "b", "c"], "a copy after it");
        assert_eq!(landed, Some(at(0, 1)), "the copy is selected");

        let scene = SceneRef::Library("new".to_string());
        let (ins, landed) =
            apply(&base, at(0, 2), &CueEdit::InsertAfter(scene)).map_err(|e| anyhow!(e))?;
        assert_eq!(names(&ins, 0), ["a", "b", "c", "new"], "inserted after c");
        assert_eq!(landed, Some(at(0, 3)), "the new cue is selected");

        let (del, landed) = apply(&base, at(0, 2), &CueEdit::Delete).map_err(|e| anyhow!(e))?;
        assert_eq!(names(&del, 0), ["a", "b"], "c is gone");
        assert_eq!(landed, Some(at(0, 1)), "its neighbour is selected");
        let (empty, landed) = apply(&base, at(1, 0), &CueEdit::Delete).map_err(|e| anyhow!(e))?;
        assert!(names(&empty, 1).is_empty(), "a section can be emptied");
        assert_eq!(landed, None, "nothing left to select there");
        Ok(())
    }

    #[test]
    fn a_setting_goes_to_every_selected_cue_and_a_move_is_refused() -> Result<()> {
        let base = playlist();
        let three = DurationSpec::parse("3m").map_err(|e| anyhow!("{e}"))?;
        let picked = [at(0, 0), at(0, 2), at(1, 0)];
        let set = apply_many(&base, &picked, &CueEdit::SetDuration(Some(three.clone())))
            .map_err(|e| anyhow!(e))?;
        let duration = |s: usize, c: usize| set.sections[s].cues[c].settings.duration.clone();
        assert_eq!(duration(0, 0), Some(three.clone()), "first");
        assert_eq!(duration(0, 1), None, "the one not picked is untouched");
        assert_eq!(duration(0, 2), Some(three.clone()), "third");
        assert_eq!(duration(1, 0), Some(three), "and the other section's");
        assert!(
            apply_many(&base, &picked, &CueEdit::Delete).is_err(),
            "structure changes one cue at a time"
        );
        assert!(
            apply_many(&base, &[at(0, 0), at(7, 0)], &CueEdit::SetEnabled(false)).is_err(),
            "a stale position refuses the whole edit"
        );
        Ok(())
    }

    #[test]
    fn settings_set_and_inherit_again() -> Result<()> {
        let base = playlist();
        let three = DurationSpec::parse("3m").map_err(|e| anyhow!("{e}"))?;
        let (set, _) = apply(&base, at(0, 1), &CueEdit::SetDuration(Some(three.clone())))
            .map_err(|e| anyhow!(e))?;
        let cue = |p: &Playlist| p.sections[0].cues[1].clone();
        assert_eq!(cue(&set).settings.duration, Some(three), "set on the cue");
        let (back, _) =
            apply(&set, at(0, 1), &CueEdit::SetDuration(None)).map_err(|e| anyhow!(e))?;
        assert_eq!(cue(&back).settings.duration, None, "inherited again");

        let (cut, _) = apply(
            &base,
            at(0, 1),
            &CueEdit::SetTransition(Some(TransitionSpec::cut())),
        )
        .map_err(|e| anyhow!(e))?;
        assert_eq!(
            cue(&cut).settings.transition,
            Some(TransitionSpec::cut()),
            "transition"
        );
        let (preset, _) = apply(&base, at(0, 1), &CueEdit::SetPreset(Some("  ".into())))
            .map_err(|e| anyhow!(e))?;
        assert_eq!(cue(&preset).preset, None, "a blank preset is none");
        let (media, _) = apply(
            &base,
            at(0, 1),
            &CueEdit::SetMedia(Some(" loops/rain ".into())),
        )
        .map_err(|e| anyhow!(e))?;
        assert_eq!(
            cue(&media).media.as_deref(),
            Some(std::path::Path::new("loops/rain")),
            "media, trimmed"
        );
        let (none, _) = apply(&media, at(0, 1), &CueEdit::SetMedia(Some(String::new())))
            .map_err(|e| anyhow!(e))?;
        assert_eq!(
            cue(&none).media,
            None,
            "a blank media path is the scene's own"
        );
        let (off, _) =
            apply(&base, at(0, 1), &CueEdit::SetEnabled(false)).map_err(|e| anyhow!(e))?;
        assert!(!cue(&off).enabled, "disabled");
        assert!(
            apply(&base, at(5, 0), &CueEdit::Delete).is_err(),
            "a stale position is refused, not guessed"
        );
        Ok(())
    }

    #[test]
    fn recorded_moves_are_cleared_by_control_or_whole_and_told_how_to_end() -> Result<()> {
        use strobe_playlist::{CueMoves, Lane, Move};
        let lane = Lane {
            values: 1,
            points: vec![Move {
                at: 0.0,
                value: [1.0, 0.0, 0.0],
            }],
        };
        let mut base = playlist();
        base.sections[0].cues[1].moves = Some(CueMoves {
            controls: [("zoom".to_string(), lane.clone())].into(),
            output: [("zoom".to_string(), lane)].into(),
            ..CueMoves::default()
        });
        let edited = |playlist: &Playlist, edit: CueEdit| -> Result<Playlist> {
            let (next, landed) = apply(playlist, at(0, 1), &edit).map_err(|e| anyhow!(e))?;
            assert_eq!(landed, Some(at(0, 1)), "the cue stays where it is");
            Ok(next)
        };
        let moves = |playlist: &Playlist| playlist.sections[0].cues[1].moves.clone();

        let looping = edited(&base, CueEdit::SetMovesEnd(MovesEnd::Loop))?;
        assert_eq!(
            moves(&looping).map(|moves| (moves.end, moves.lanes())),
            Some((MovesEnd::Loop, 2)),
            "only the end changed"
        );
        let clear = |bank| CueEdit::ClearLane(bank, "zoom".to_string());
        let one = edited(&base, clear(Bank::Scene))?;
        assert_eq!(
            moves(&one).map(|moves| (moves.controls.len(), moves.output.len())),
            Some((0, 1)),
            "the scene's, not the output's of the same name"
        );
        let none = edited(&one, clear(Bank::Output))?;
        assert_eq!(moves(&none), None, "without lanes there is no recording");
        assert_eq!(moves(&edited(&base, CueEdit::ClearMoves)?), None, "whole");
        assert!(
            apply_many(&base, &[at(0, 0), at(0, 1)], &clear(Bank::Scene)).is_err(),
            "a control is one cue's"
        );
        Ok(())
    }
}

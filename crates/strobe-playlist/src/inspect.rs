// ============================================================================
// Module:       strobe_playlist::inspect
// Description:  The authoring view of a cue and of a selection of cues:
//               which fields are inherited or overridden, what a selection
//               shares and where it is mixed, and setting or resetting one
//               field on many cues at once.
//
// Dependencies: crate::{model, resolve}
// ============================================================================

//! The inheritance inspector's model (backlog U-07, D714).
//!
//! The LIST pane edits five fields of a cue: its length, its transition,
//! its preset, its media and its palette. Length, transition and palette
//! inherit (cue, section, playlist, built-in, [`mod@crate::resolve`]);
//! preset and media are the cue's
//! own or nothing, where nothing means the scene's own start and picture.
//! So every field is either **overridden** on the cue, and can be reset, or
//! **inherited**, from a named level.
//!
//! A selection of several cues is summarised field by field as
//! [`Shared::Same`] when every cue resolves to the same value, or
//! [`Shared::Mixed`] when they differ. Both the value a cue *plays* and
//! where it comes from are summarised, so a selection where one cue sets
//! 3 minutes and the others inherit 3 minutes reads "3:00" with a mixed
//! source, and still offers a reset.
//!
//! [`set`] writes one field on every selected cue, on a copy, all or
//! nothing; [`reset`] is [`set`] with the field's inherited value. Neither
//! moves a cue, so the positions stay valid for the whole edit.

use crate::duration::DurationSpec;
use crate::model::{Cue, Playlist, TransitionSpec};
use crate::resolve::{Origin, ResolvedCue, resolve_cue};
use std::path::PathBuf;

/// A cue as authored: its section's index and its place in that section.
pub type Position = (usize, usize);

/// A field the cue card edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// How long the cue lasts. Inherits.
    Duration,
    /// How the show arrives at it. Inherits.
    Transition,
    /// The scene preset it starts from. The cue's own, or the scene's start.
    Preset,
    /// The picture behind `syn_Media`. The cue's own, or the scene's.
    Media,
    /// The palette the output is put into (D1272). Inherits; with none at
    /// any level, the one in force stays.
    Palette,
}

impl Field {
    /// Every field, in the card's order.
    pub const ALL: [Self; 5] = [
        Self::Duration,
        Self::Transition,
        Self::Preset,
        Self::Media,
        Self::Palette,
    ];

    /// The value that makes the field inherited again.
    pub fn inherited(self) -> FieldValue {
        match self {
            Self::Duration => FieldValue::Duration(None),
            Self::Transition => FieldValue::Transition(None),
            Self::Preset => FieldValue::Preset(None),
            Self::Media => FieldValue::Media(None),
            Self::Palette => FieldValue::Palette(None),
        }
    }
}

/// A value to write into one field of a cue; `None` inherits.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldValue {
    /// The cue's length.
    Duration(Option<DurationSpec>),
    /// The cue's transition.
    Transition(Option<TransitionSpec>),
    /// The cue's preset; a blank name is none.
    Preset(Option<String>),
    /// The cue's media path; a blank path is none.
    Media(Option<PathBuf>),
    /// The cue's palette name; a blank one is none written.
    Palette(Option<String>),
}

impl FieldValue {
    /// The field this value is for.
    pub fn field(&self) -> Field {
        match self {
            Self::Duration(_) => Field::Duration,
            Self::Transition(_) => Field::Transition,
            Self::Preset(_) => Field::Preset,
            Self::Media(_) => Field::Media,
            Self::Palette(_) => Field::Palette,
        }
    }

    /// Writes the value into `cue`. Preset names and media paths are
    /// trimmed, and a blank one is none.
    pub fn write(&self, cue: &mut Cue) {
        match self {
            Self::Duration(duration) => cue.settings.duration = duration.clone(),
            Self::Transition(transition) => cue.settings.transition = transition.clone(),
            Self::Preset(preset) => {
                cue.preset = preset
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string);
            }
            Self::Media(media) => {
                cue.media = media
                    .as_ref()
                    .map(|path| {
                        path.to_str()
                            .map_or_else(|| path.clone(), |text| PathBuf::from(text.trim()))
                    })
                    .filter(|path| !path.as_os_str().is_empty());
            }
            Self::Palette(palette) => {
                cue.settings.palette = palette
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string);
            }
        }
    }
}

/// Where a field's value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Written on the cue itself; a reset removes it.
    Overridden,
    /// Not written on the cue: the level named supplies it.
    /// [`Origin::Builtin`] for preset and media means the scene's own.
    Inherited(Origin),
}

impl Source {
    /// Whether the cue writes the field itself.
    pub fn is_overridden(self) -> bool {
        matches!(self, Self::Overridden)
    }
}

/// One field's value across a selection.
#[derive(Debug, Clone, PartialEq)]
pub enum Shared<T> {
    /// Every selected cue has this.
    Same(T),
    /// The selected cues differ.
    Mixed,
}

impl<T: PartialEq> Shared<T> {
    /// The shared value of `values`, `Mixed` if any two differ, or `None`
    /// for no values at all.
    pub fn of(values: impl IntoIterator<Item = T>) -> Option<Self> {
        let mut values = values.into_iter();
        let first = values.next()?;
        for value in values {
            if value != first {
                return Some(Self::Mixed);
            }
        }
        Some(Self::Same(first))
    }

    /// The value when every cue shares it.
    pub fn same(&self) -> Option<&T> {
        match self {
            Self::Same(value) => Some(value),
            Self::Mixed => None,
        }
    }

    /// Whether the selected cues differ.
    pub fn is_mixed(&self) -> bool {
        matches!(self, Self::Mixed)
    }
}

/// One field of a selection: the value it plays and where that comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldSummary<T> {
    /// The value each cue plays.
    pub value: Shared<T>,
    /// Where each cue's value comes from.
    pub source: Shared<Source>,
    /// Whether at least one selected cue overrides the field, so a reset
    /// would change something.
    pub any_overridden: bool,
}

/// What the selected cues share, field by field.
#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    /// How many cues are selected.
    pub count: usize,
    /// Their lengths.
    pub duration: FieldSummary<DurationSpec>,
    /// Their transitions.
    pub transition: FieldSummary<TransitionSpec>,
    /// Their presets (`None` is the scene's own start).
    pub preset: FieldSummary<Option<String>>,
    /// Their media (`None` is the scene's own).
    pub media: FieldSummary<Option<PathBuf>>,
    /// Their palettes (`None` keeps the one in force).
    pub palette: FieldSummary<Option<String>>,
}

impl Selection {
    /// Whether at least one selected cue overrides `field`.
    pub fn any_overridden(&self, field: Field) -> bool {
        match field {
            Field::Duration => self.duration.any_overridden,
            Field::Transition => self.transition.any_overridden,
            Field::Preset => self.preset.any_overridden,
            Field::Media => self.media.any_overridden,
            Field::Palette => self.palette.any_overridden,
        }
    }

    /// Where `field` comes from across the selection.
    pub fn source(&self, field: Field) -> &Shared<Source> {
        match field {
            Field::Duration => &self.duration.source,
            Field::Transition => &self.transition.source,
            Field::Preset => &self.preset.source,
            Field::Media => &self.media.source,
            Field::Palette => &self.palette.source,
        }
    }

    /// Whether the selected cues play different values for `field`.
    pub fn is_mixed(&self, field: Field) -> bool {
        match field {
            Field::Duration => self.duration.value.is_mixed(),
            Field::Transition => self.transition.value.is_mixed(),
            Field::Preset => self.preset.value.is_mixed(),
            Field::Media => self.media.value.is_mixed(),
            Field::Palette => self.palette.value.is_mixed(),
        }
    }
}

/// Where `field` of the resolved cue `cue` comes from.
pub fn source(cue: &ResolvedCue, field: Field) -> Source {
    let inherits = |origin: Origin| match origin {
        Origin::Cue => Source::Overridden,
        Origin::Builtin | Origin::Playlist | Origin::Section => Source::Inherited(origin),
    };
    let own = |set: bool| {
        if set {
            Source::Overridden
        } else {
            Source::Inherited(Origin::Builtin)
        }
    };
    match field {
        Field::Duration => inherits(cue.origins.duration),
        Field::Transition => inherits(cue.origins.transition),
        Field::Preset => own(cue.preset.is_some()),
        Field::Media => own(cue.media.is_some()),
        Field::Palette => inherits(cue.origins.palette),
    }
}

/// Where `field` of the cue at `at` comes from, or `None` if there is no
/// such cue.
pub fn field_source(playlist: &Playlist, at: Position, field: Field) -> Option<Source> {
    resolve_cue(playlist, at.0, at.1).map(|cue| source(&cue, field))
}

/// What the cues at `selected` share. `None` when the selection is empty
/// or names a cue that is not in the playlist.
pub fn summarize(playlist: &Playlist, selected: &[Position]) -> Option<Selection> {
    let cues = selected
        .iter()
        .map(|at| resolve_cue(playlist, at.0, at.1))
        .collect::<Option<Vec<_>>>()?;
    Some(Selection {
        count: cues.len(),
        duration: summary(&cues, Field::Duration, |c| c.duration.clone())?,
        transition: summary(&cues, Field::Transition, |c| c.transition.clone())?,
        preset: summary(&cues, Field::Preset, |c| c.preset.clone())?,
        media: summary(&cues, Field::Media, |c| c.media.clone())?,
        palette: summary(&cues, Field::Palette, |c| c.palette.clone())?,
    })
}

/// One field of `cues`, its value read with `value`; `None` for no cues.
fn summary<T: PartialEq>(
    cues: &[ResolvedCue],
    field: Field,
    value: impl Fn(&ResolvedCue) -> T,
) -> Option<FieldSummary<T>> {
    let sources: Vec<Source> = cues.iter().map(|cue| source(cue, field)).collect();
    let any_overridden = sources.iter().any(|s| s.is_overridden());
    Some(FieldSummary {
        value: Shared::of(cues.iter().map(value))?,
        source: Shared::of(sources)?,
        any_overridden,
    })
}

/// A position in a selection that is not in the playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("cue {} of section {} is no longer in the playlist", .0.1 + 1, .0.0 + 1)]
pub struct Stale(pub Position);

/// `playlist` with `value` written on every cue at `selected`. All or
/// nothing: a stale position refuses the whole edit.
pub fn set(
    playlist: &Playlist,
    selected: &[Position],
    value: &FieldValue,
) -> Result<Playlist, Stale> {
    let mut next = playlist.clone();
    for at in selected {
        let cue = next
            .sections
            .get_mut(at.0)
            .and_then(|section| section.cues.get_mut(at.1))
            .ok_or(Stale(*at))?;
        value.write(cue);
    }
    Ok(next)
}

/// `playlist` with `field` inherited again on every cue at `selected`.
pub fn reset(playlist: &Playlist, selected: &[Position], field: Field) -> Result<Playlist, Stale> {
    set(playlist, selected, &field.inherited())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{SceneRef, Section};
    use anyhow::{Result, anyhow};

    fn spec(text: &str) -> Result<DurationSpec> {
        DurationSpec::parse(text).map_err(|e| anyhow!("{e}"))
    }

    /// A playlist lasting 2 minutes, a section of 1 minute holding three
    /// cues, the middle one setting its own 30 seconds and a cut.
    fn show() -> Result<Playlist> {
        let mut playlist = Playlist::new("show");
        playlist.defaults.duration = Some(spec("2m")?);
        let mut first = Section::new("first");
        first.defaults.duration = Some(spec("1m")?);
        for name in ["a", "b", "c"] {
            first
                .cues
                .push(Cue::new(SceneRef::Library(name.to_string())));
        }
        let mut second = Section::new("second");
        second
            .cues
            .push(Cue::new(SceneRef::Library("d".to_string())));
        playlist.sections.push(first);
        playlist.sections.push(second);
        let b = playlist
            .sections
            .get_mut(0)
            .and_then(|s| s.cues.get_mut(1))
            .ok_or_else(|| anyhow!("no cue b"))?;
        b.settings.duration = Some(spec("30s")?);
        b.settings.transition = Some(TransitionSpec::cut());
        b.preset = Some("warm".to_string());
        Ok(playlist)
    }

    #[test]
    fn each_field_says_whether_it_is_inherited_and_from_where() -> Result<()> {
        let show = show()?;
        let of = |at, field| field_source(&show, at, field).ok_or_else(|| anyhow!("no cue"));
        assert_eq!(
            of((0, 0), Field::Duration)?,
            Source::Inherited(Origin::Section),
            "a's length comes from its section"
        );
        assert_eq!(
            of((1, 0), Field::Duration)?,
            Source::Inherited(Origin::Playlist),
            "d's from the playlist"
        );
        assert_eq!(
            of((0, 0), Field::Transition)?,
            Source::Inherited(Origin::Builtin),
            "nobody set a transition: the built-in"
        );
        assert_eq!(
            of((0, 1), Field::Duration)?,
            Source::Overridden,
            "b sets its own length"
        );
        assert_eq!(
            of((0, 1), Field::Preset)?,
            Source::Overridden,
            "and its preset"
        );
        assert_eq!(
            of((0, 0), Field::Media)?,
            Source::Inherited(Origin::Builtin),
            "no media is the scene's own"
        );
        assert_eq!(
            field_source(&show, (4, 0), Field::Duration),
            None,
            "no such cue"
        );
        Ok(())
    }

    #[test]
    fn reset_inherits_again_and_leaves_the_rest() -> Result<()> {
        let show = show()?;
        let back = reset(&show, &[(0, 1)], Field::Duration)?;
        assert_eq!(
            field_source(&back, (0, 1), Field::Duration),
            Some(Source::Inherited(Origin::Section)),
            "b's length is the section's again"
        );
        assert_eq!(
            field_source(&back, (0, 1), Field::Transition),
            Some(Source::Overridden),
            "its transition is still its own"
        );
        let cleared = reset(&back, &[(0, 1)], Field::Preset)?;
        assert_eq!(
            field_source(&cleared, (0, 1), Field::Preset),
            Some(Source::Inherited(Origin::Builtin)),
            "no preset: the scene's own start"
        );
        assert_eq!(
            field_source(&show, (0, 1), Field::Duration),
            Some(Source::Overridden),
            "the original is untouched"
        );
        assert_eq!(
            reset(&show, &[(0, 1), (9, 9)], Field::Duration),
            Err(Stale((9, 9))),
            "a stale position refuses the whole reset"
        );
        Ok(())
    }

    #[test]
    fn a_selection_is_mixed_where_its_cues_differ() -> Result<()> {
        let show = show()?;
        let all = [(0, 0), (0, 1), (0, 2)];
        let picked = summarize(&show, &all).ok_or_else(|| anyhow!("no summary"))?;
        assert_eq!(picked.count, 3, "three cues");
        assert!(
            picked.duration.value.is_mixed(),
            "1m, 30s, 1m: the length is mixed"
        );
        assert!(picked.source(Field::Duration).is_mixed(), "and its source");
        assert!(picked.any_overridden(Field::Duration), "a reset would help");
        assert!(
            picked.is_mixed(Field::Preset),
            "one cue has a preset, the others not"
        );
        assert_eq!(
            picked.media.value,
            Shared::Same(None),
            "nobody sets media: shared"
        );
        assert!(!picked.any_overridden(Field::Media), "nothing to reset");

        let two = summarize(&show, &[(0, 0), (0, 2)]).ok_or_else(|| anyhow!("no summary"))?;
        assert_eq!(
            two.duration.value,
            Shared::Same(spec("1m")?),
            "a and c share the section's minute"
        );
        assert_eq!(
            two.duration.source,
            Shared::Same(Source::Inherited(Origin::Section)),
            "from the section"
        );
        assert_eq!(summarize(&show, &[]), None, "nothing selected");
        assert_eq!(summarize(&show, &[(0, 0), (3, 0)]), None, "a stale cue");
        Ok(())
    }

    #[test]
    fn a_multi_edit_makes_a_mixed_field_shared() -> Result<()> {
        let show = show()?;
        let all = [(0, 0), (0, 1), (1, 0)];
        let five = spec("5m")?;
        let set = set(&show, &all, &FieldValue::Duration(Some(five.clone())))?;
        let picked = summarize(&set, &all).ok_or_else(|| anyhow!("no summary"))?;
        assert_eq!(
            picked.duration.value,
            Shared::Same(five),
            "every cue is 5 minutes now"
        );
        assert_eq!(
            picked.duration.source,
            Shared::Same(Source::Overridden),
            "set on each"
        );
        assert!(
            picked.transition.value.is_mixed(),
            "the transitions were not touched"
        );
        assert_eq!(
            field_source(&set, (0, 2), Field::Duration),
            Some(Source::Inherited(Origin::Section)),
            "the cue not selected is untouched"
        );

        let fade = TransitionSpec::crossfade(4.0);
        let faded = super::set(&set, &all, &FieldValue::Transition(Some(fade.clone())))?;
        let picked = summarize(&faded, &all).ok_or_else(|| anyhow!("no summary"))?;
        assert_eq!(picked.transition.value, Shared::Same(fade), "one fade");

        let reset_all = reset(&faded, &all, Field::Duration)?;
        let picked = summarize(&reset_all, &all).ok_or_else(|| anyhow!("no summary"))?;
        assert!(
            !picked.any_overridden(Field::Duration),
            "a reset of the selection inherits every length again"
        );
        assert!(
            picked.duration.value.is_mixed(),
            "section and playlist lengths differ again"
        );
        Ok(())
    }

    #[test]
    fn a_palette_is_set_on_a_cue_and_reset_to_the_level_above() -> Result<()> {
        let mut show = show()?;
        show.defaults.palette = Some("Ember".into());
        assert_eq!(
            field_source(&show, (0, 0), Field::Palette),
            Some(Source::Inherited(Origin::Playlist)),
            "the playlist's palette"
        );
        let own = set(&show, &[(0, 0)], &FieldValue::Palette(Some(" Ice ".into())))?;
        let picked = summarize(&own, &[(0, 0)]).ok_or_else(|| anyhow!("no summary"))?;
        assert_eq!(
            picked.palette.value,
            Shared::Same(Some("Ice".to_string())),
            "the cue's own, trimmed"
        );
        assert!(picked.any_overridden(Field::Palette), "and it can be reset");
        let both = summarize(&own, &[(0, 0), (0, 1)]).ok_or_else(|| anyhow!("no summary"))?;
        assert!(both.is_mixed(Field::Palette), "Ice and Ember");
        let back = reset(&own, &[(0, 0)], Field::Palette)?;
        assert_eq!(back, show, "reset puts it back as it was");
        Ok(())
    }

    #[test]
    fn blank_presets_and_media_are_none() -> Result<()> {
        let show = show()?;
        let blank = set(&show, &[(0, 1)], &FieldValue::Preset(Some("  ".into())))?;
        assert_eq!(
            field_source(&blank, (0, 1), Field::Preset),
            Some(Source::Inherited(Origin::Builtin)),
            "a blank preset is the scene's own start"
        );
        let media = set(
            &show,
            &[(0, 0)],
            &FieldValue::Media(Some(PathBuf::from(" loops/rain "))),
        )?;
        let cue = media
            .sections
            .first()
            .and_then(|s| s.cues.first())
            .ok_or_else(|| anyhow!("no cue"))?;
        assert_eq!(
            cue.media.as_deref(),
            Some(std::path::Path::new("loops/rain")),
            "trimmed"
        );
        let none = set(&media, &[(0, 0)], &FieldValue::Media(Some(PathBuf::new())))?;
        assert_eq!(
            field_source(&none, (0, 0), Field::Media),
            Some(Source::Inherited(Origin::Builtin)),
            "a blank path is the scene's own"
        );
        assert_eq!(
            FieldValue::Media(None).field(),
            Field::Media,
            "values name their field"
        );
        Ok(())
    }
}

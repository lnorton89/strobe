// ============================================================================
// Module:       strobe_app::lan_show
// Description:  The phone's show surface as the app builds it (D763): the
//               lists (cues, library, presets, favourites, pinned macros),
//               rebuilt only when they change or every few seconds, and the
//               live numbers; and the checks an argument-taking action passes
//               before it runs.
//
// Dependencies: strobe-remote (show types), strobe-io (MacroSet),
//               strobe-scene (FavSlots, ControlBank); crate::{library, show,
//               palette}
// ============================================================================

//! The show surface's app half (D763).
//!
//! A phone that opened the show surface is sent the show's lists and its
//! live numbers. The lists are strings (a thousand scene names), so they are
//! not built every publish: [`ShowFeed::lists`] builds them when a cheap
//! fingerprint of their sources moves (lengths, the playlist's revision, the
//! buffers' addresses) and, so nothing stale lasts, at least every
//! [`REFRESH`]. Nothing is built while no phone looks.
//!
//! [`act_check`] is to an [`Act`] what `lan::refusal` is to a command: why
//! it cannot run now, in words the phone shows, or the `Action` to run.

use crate::library::Entry;
use crate::palette::Palette;
use crate::show::Show;
use crate::ui::Action;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};
use strobe_io::MacroSet;
use strobe_remote::bridge::ShowSections;
use strobe_remote::show::{Act, Cue, MacroButton, PaletteItem, SceneItem, ShowLists};
use strobe_scene::preset::FavSlots;

/// The longest the lists go without a rebuild while a phone looks.
pub const REFRESH: Duration = Duration::from_secs(2);

/// What the lists are built from.
#[derive(Clone, Copy)]
pub struct Sources<'a> {
    /// The scene library.
    pub library: &'a [Entry],
    /// The loaded playlist, if any.
    pub show: Option<&'a Show>,
    /// The playing scene's presets.
    pub presets: &'a [String],
    /// The favourite slots.
    pub favs: &'a FavSlots,
    /// The performance macros.
    pub macros: &'a MacroSet,
    /// The theme, for the macros' colours.
    pub palette: &'a Palette,
    /// The palettes the output can be put into.
    pub colours: &'a strobe_scene::palette::Library,
}

/// When the lists were last built, and from what.
#[derive(Debug, Default)]
pub struct ShowFeed {
    key: Option<u64>,
    built: Option<Instant>,
}

impl ShowFeed {
    /// The lists, when they may have changed since the last build; `None`
    /// when nothing moved and the last build is recent.
    pub fn lists(&mut self, sources: Sources<'_>, now: Instant) -> Option<ShowLists> {
        let key = fingerprint(sources);
        let recent = self
            .built
            .is_some_and(|at| now.saturating_duration_since(at) < REFRESH);
        if self.key == Some(key) && recent {
            return None;
        }
        self.key = Some(key);
        self.built = Some(now);
        Some(build(sources))
    }

    /// Forgets the last build, so the next phone to look gets fresh lists.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// A cheap fingerprint of the lists' sources: no string is read.
fn fingerprint(sources: Sources<'_>) -> u64 {
    let mut hasher = DefaultHasher::new();
    sources.library.len().hash(&mut hasher);
    sources.library.as_ptr().hash(&mut hasher);
    if let Some(show) = sources.show {
        show.rev().hash(&mut hasher);
        show.rows().len().hash(&mut hasher);
        show.rows().as_ptr().hash(&mut hasher);
    }
    sources.presets.len().hash(&mut hasher);
    sources.presets.as_ptr().hash(&mut hasher);
    for fav in sources.favs.iter() {
        fav.map(|f| (f.scene.len(), f.preset.as_ref().map(String::len)))
            .hash(&mut hasher);
    }
    for found in sources.macros.all() {
        (
            found.id,
            found.pinned,
            found.enabled,
            found.color,
            found.name.len(),
        )
            .hash(&mut hasher);
    }
    sources.colours.revision().hash(&mut hasher);
    hasher.finish()
}

/// Builds the lists. Bounded later, by the bridge.
fn build(sources: Sources<'_>) -> ShowLists {
    let cues = sources.show.map_or_else(Vec::new, |show| {
        show.rows()
            .iter()
            .map(|row| Cue {
                // A section is named on its first cue only.
                section: (row.cue == 0 && !row.section_name.is_empty())
                    .then(|| row.section_name.clone()),
                scene: row.scene.clone(),
                length_ms: (!row.open_ended && row.duration.is_finite() && row.duration > 0.0)
                    .then(|| (row.duration * 1000.0).round() as u64),
            })
            .collect()
    });
    let macros = sources
        .macros
        .pinned()
        .filter(|found| found.enabled)
        .map(|found| MacroButton {
            id: found.id,
            name: found.name.clone(),
            color: found.color.map(|index| {
                hex(sources
                    .palette
                    .series(usize::from(index), usize::from(strobe_io::macros::COLOURS)))
            }),
        })
        .collect();
    ShowLists {
        playlist: sources.show.map(|show| show.name().to_string()),
        cues,
        scenes: sources
            .library
            .iter()
            .map(|entry| {
                // The desktop's generated cover for the same name (D474), so
                // a scene looks the same on the phone (D767).
                let (a, b) = crate::ui::widgets::scene_colours(sources.palette, &entry.name);
                SceneItem {
                    name: entry.name.clone(),
                    cover: [hex(a), hex(b)],
                    picture: entry.thumbnail.is_some(),
                }
            })
            .collect(),
        presets: sources.presets.to_vec(),
        favs: sources
            .favs
            .iter()
            .map(|fav| {
                fav.map(|f| match &f.preset {
                    Some(preset) => format!("{} \u{b7} {preset}", f.scene),
                    None => f.scene.clone(),
                })
            })
            .collect(),
        macros,
        palettes: sources
            .colours
            .all()
            .iter()
            .map(|one| PaletteItem {
                name: one.name().to_string(),
                colours: one
                    .colours()
                    .iter()
                    .copied()
                    .map(strobe_scene::palette::to_hex)
                    .collect(),
            })
            .collect(),
    }
}

/// `rgb` as `#rrggbb`.
fn hex(rgb: crate::color::Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb.r, rgb.g, rgb.b)
}

/// What an [`Act`] needs to be checked against.
#[derive(Clone, Copy)]
pub struct ActContext<'a> {
    /// The loaded playlist, if any, and whether it is ready.
    pub show: Option<(&'a Show, bool)>,
    /// The scene library, as the lists were built from it.
    pub scenes: &'a [Entry],
    /// The playing scene's presets, if a scene plays.
    pub presets: Option<&'a [String]>,
    /// The favourite slots.
    pub favs: &'a FavSlots,
    /// The performance macros.
    pub macros: &'a MacroSet,
    /// The palettes the output can be put into.
    pub colours: &'a strobe_scene::palette::Library,
    /// The show revisions at which the cues and the favourite slots last
    /// changed (L-16).
    pub sections: ShowSections,
}

/// What to do with an act.
#[derive(Debug, Clone, PartialEq)]
pub enum ActPlan {
    /// Run this action.
    Run(Action),
    /// Set the meta control named so to this stored value.
    Meta(&'static str, f32),
    /// Refuse, with what the phone shows.
    Refuse(&'static str),
}

/// Whether the item an act points at is still the one the phone saw (D852).
/// The lists are rebuilt every [`REFRESH`], so a rescan in between can move
/// an index. A page that sent no name (an older one) gets the bounds check
/// alone. The phone's name is cut to the label bound, as the lists are.
fn still_named(sent: &Option<String>, now: &str) -> bool {
    sent.as_deref()
        .is_none_or(|sent| sent == strobe_remote::show::label(now))
}

/// Why `act` cannot run now, or what to run. The reasons say what to do.
pub fn act_check(act: &Act, now: ActContext<'_>) -> ActPlan {
    match act {
        Act::Cue { index, name, rev } => match now.show {
            None => ActPlan::Refuse("needs a playlist; load one on the desktop"),
            Some((_, false)) => ActPlan::Refuse("the playlist is still preparing"),
            Some((show, true)) => match show.rows().get(*index as usize) {
                // A name alone passes a stale index when a scene repeats
                // (L-16): the revision the phone saw must not predate the
                // last change to the cues.
                Some(_) if rev.is_some_and(|seen| seen < now.sections.cues) => {
                    ActPlan::Refuse("the playlist changed; look again and pick the cue")
                }
                Some(row) if still_named(name, &row.scene) => {
                    ActPlan::Run(Action::JumpToCue(*index as usize))
                }
                Some(_) => ActPlan::Refuse("the playlist changed; look again and pick the cue"),
                None => ActPlan::Refuse("that cue is not in the playlist any more"),
            },
        },
        Act::Scene { index, name } => match now.scenes.get(*index as usize) {
            Some(entry) if still_named(name, &entry.name) => {
                ActPlan::Run(Action::Load(*index as usize))
            }
            Some(_) => ActPlan::Refuse("the library changed; look again and pick the scene"),
            None => ActPlan::Refuse("that scene is not in the library any more"),
        },
        Act::Preset { name } => match now.presets {
            None => ActPlan::Refuse("no scene is playing"),
            Some(names) if names.contains(name) => ActPlan::Run(Action::RecallPreset(name.clone())),
            Some(_) => ActPlan::Refuse("the playing scene has no preset by that name"),
        },
        Act::Palette { .. } if now.presets.is_none() => ActPlan::Refuse("no scene is playing"),
        // By the name as it was sent, which may be cut to the label bound.
        Act::Palette { name } => match name.as_ref().map(|sent| {
            let mut all = now.colours.all().iter();
            all.find(|one| *sent == strobe_remote::show::label(one.name()))
        }) {
            None => ActPlan::Run(Action::Palette(crate::colour_palettes::Act::Choose(None))),
            Some(Some(found)) => ActPlan::Run(Action::Palette(
                crate::colour_palettes::Act::Choose(Some(found.name().to_string())),
            )),
            Some(None) => ActPlan::Refuse("that palette is not there any more"),
        },
        Act::Fav { rev, .. } if rev.is_some_and(|seen| seen < now.sections.favs) => {
            ActPlan::Refuse("the favourites changed; look again and pick the slot")
        }
        Act::Fav { slot, .. } if now.favs.get(*slot as usize).is_some() => {
            ActPlan::Run(Action::RecallFav(*slot as usize))
        }
        Act::Fav { .. } => ActPlan::Refuse("that favourite slot is empty"),
        Act::Macro { id, down } => match now.macros.get(*id) {
            Some(found) if found.enabled => ActPlan::Run(Action::MacroKey {
                id: *id,
                down: *down,
            }),
            Some(_) => ActPlan::Refuse("that macro is switched off"),
            None => ActPlan::Refuse("that macro is not there any more"),
        },
        Act::Meta { key, value } => {
            if now.presets.is_none() {
                ActPlan::Refuse("no scene is playing")
            } else {
                ActPlan::Meta(key.control(), *value)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use strobe_io::{Macro, Target};
    use strobe_remote::show::MetaKey;
    use strobe_scene::preset::Fav;

    static PALETTES: std::sync::LazyLock<strobe_scene::palette::Library> =
        std::sync::LazyLock::new(Default::default);

    fn context<'a>(
        favs: &'a FavSlots,
        macros: &'a MacroSet,
        presets: Option<&'a [String]>,
        scenes: &'a [Entry],
    ) -> ActContext<'a> {
        ActContext {
            show: None,
            scenes,
            presets,
            favs,
            macros,
            colours: &PALETTES,
            sections: ShowSections::default(),
        }
    }

    /// A playlist of `names` over an empty library: its rows exist, nothing
    /// is compiled.
    fn show_of(names: &[&str]) -> Show {
        use strobe_playlist::{Cue as PlaylistCue, Playlist, SceneRef, Section};
        let mut playlist = Playlist::new("tonight");
        let mut section = Section::new("all");
        for name in names {
            section
                .cues
                .push(PlaylistCue::new(SceneRef::Library((*name).to_string())));
        }
        playlist.sections.push(section);
        let library = crate::library::Library {
            dir: std::path::PathBuf::from("no-library"),
            folders: Vec::new(),
            entries: Vec::new(),
        };
        Show::new(None, playlist, &library, None, None)
    }

    #[test]
    fn a_cue_act_from_before_a_removed_cue_is_refused_though_the_name_matches() {
        // The phone saw [A, A, A] and tapped the second A (index 1).
        // Cue 0 was removed since: index 1 is still named A, but it is the
        // cue that was third.
        let after = show_of(&["A", "A"]);
        let favs = FavSlots::default();
        let macros = MacroSet::default();
        let mut now = context(&favs, &macros, None, &[]);
        now.show = Some((&after, true));
        let tap = Act::Cue {
            index: 1,
            name: Some("A".into()),
            rev: Some(4),
        };
        assert_eq!(
            act_check(&tap, now),
            ActPlan::Run(Action::JumpToCue(1)),
            "the cues have not changed since revision 4: the name check passes"
        );
        now.sections = ShowSections { cues: 5, favs: 0 };
        assert!(
            matches!(act_check(&tap, now), ActPlan::Refuse(reason) if reason.contains("changed")),
            "the cues changed at revision 5, after the phone's 4"
        );
        let old_page = Act::Cue {
            index: 1,
            name: Some("A".into()),
            rev: None,
        };
        assert_eq!(
            act_check(&old_page, now),
            ActPlan::Run(Action::JumpToCue(1)),
            "a page that sends no revision keeps the name check alone"
        );
        let slot = Act::Fav {
            slot: 0,
            rev: Some(1),
        };
        now.sections = ShowSections { cues: 0, favs: 2 };
        assert!(
            matches!(act_check(&slot, now), ActPlan::Refuse(_)),
            "a favourite act from before the slots changed"
        );
    }

    #[test]
    fn acts_are_checked_against_what_the_app_has() {
        let mut favs = FavSlots::default();
        favs.set(
            1,
            Fav {
                scene: "Aurora".into(),
                preset: None,
            },
        );
        let mut macros = MacroSet::default();
        let id = macros.add(Macro::new(
            "Flash",
            Target::Meta {
                name: "master".into(),
                component: None,
            },
        ));
        let presets = vec!["Warm".to_string()];
        let scenes: Vec<Entry> = ["A", "B", "C"]
            .iter()
            .map(|n| Entry::new((*n).to_string(), std::path::PathBuf::from(*n)))
            .collect();
        let now = context(&favs, &macros, Some(&presets), &scenes);
        assert_eq!(
            act_check(
                &Act::Cue {
                    index: 0,
                    name: None,
                    rev: None
                },
                now
            ),
            ActPlan::Refuse("needs a playlist; load one on the desktop"),
            "no playlist"
        );
        assert_eq!(
            act_check(
                &Act::Scene {
                    index: 2,
                    name: None
                },
                now
            ),
            ActPlan::Run(Action::Load(2)),
            "a scene in the library"
        );
        assert!(
            matches!(
                act_check(
                    &Act::Scene {
                        index: 3,
                        name: None
                    },
                    now
                ),
                ActPlan::Refuse(_)
            ),
            "one past it"
        );
        assert_eq!(
            act_check(
                &Act::Scene {
                    index: 2,
                    name: Some("C".into())
                },
                now
            ),
            ActPlan::Run(Action::Load(2)),
            "the scene the phone saw"
        );
        assert!(
            matches!(
                act_check(
                    &Act::Scene {
                        index: 2,
                        name: Some("B".into())
                    },
                    now
                ),
                ActPlan::Refuse(_)
            ),
            "a rescan moved another scene to that index"
        );
        assert_eq!(
            act_check(
                &Act::Preset {
                    name: "Warm".into()
                },
                now
            ),
            ActPlan::Run(Action::RecallPreset("Warm".into())),
            "a preset the scene has"
        );
        assert!(
            matches!(
                act_check(
                    &Act::Preset {
                        name: "Cold".into()
                    },
                    now
                ),
                ActPlan::Refuse(_)
            ),
            "one it has not"
        );
        let choose = |name: Option<&str>| {
            let name = name.map(str::to_string);
            ActPlan::Run(Action::Palette(crate::colour_palettes::Act::Choose(name)))
        };
        for (name, plan) in [
            (Some("Ember"), choose(Some("Ember"))),
            (None, choose(None)),
            (
                Some("Gone"),
                ActPlan::Refuse("that palette is not there any more"),
            ),
        ] {
            let act = Act::Palette {
                name: name.map(str::to_string),
            };
            assert_eq!(act_check(&act, now), plan, "palette {name:?}");
        }
        assert_eq!(
            act_check(&Act::Fav { slot: 1, rev: None }, now),
            ActPlan::Run(Action::RecallFav(1)),
            "a filled slot"
        );
        assert!(
            matches!(
                act_check(&Act::Fav { slot: 0, rev: None }, now),
                ActPlan::Refuse(_)
            ),
            "an empty one"
        );
        assert_eq!(
            act_check(&Act::Macro { id, down: true }, now),
            ActPlan::Run(Action::MacroKey { id, down: true }),
            "a macro"
        );
        assert!(
            matches!(
                act_check(
                    &Act::Macro {
                        id: id + 9,
                        down: true
                    },
                    now
                ),
                ActPlan::Refuse(_)
            ),
            "a macro that is not there"
        );
        assert_eq!(
            act_check(
                &Act::Meta {
                    key: MetaKey::Speed,
                    value: 0.25
                },
                now
            ),
            ActPlan::Meta("audio_speed", 0.25),
            "a meta control"
        );
        let idle = context(&favs, &macros, None, &scenes);
        assert!(
            matches!(
                act_check(
                    &Act::Meta {
                        key: MetaKey::Master,
                        value: 0.5
                    },
                    idle
                ),
                ActPlan::Refuse(_)
            ),
            "nothing playing, no meta bank"
        );
    }
}

// ============================================================================
// Module:       strobe_remote::show
// Description:  The show surface a phone browses and drives (D763): the
//               playlist's cues, the library, presets, favourite slots and
//               pinned macros as lists; the live numbers; the bounded actions
//               that take an argument; and the host list for the picker.
//
// Dependencies: serde
// ============================================================================

//! The phone's show surface (D763).
//!
//! Version 1 gave a phone ten argument-free commands (next, hold,
//! blackout...). A phone that sends `show_open` also gets:
//!
//! - [`ShowLists`]: what there is to pick from (the playlist's cues, the
//!   scene library, the playing scene's presets, the favourite slots and the
//!   pinned macros), sent when it changes, which is rarely.
//! - [`LiveState`]: the numbers that move (which cue and scene, the preset,
//!   BPM, input level, the master and the audio gains), at the state rate.
//!
//! and may send an [`Act`]: jump to a cue, load a library scene, recall a
//! preset or a favourite, press a pinned macro, or set one of four meta
//! controls. Every argument is an index into a list the host sent, a name
//! it sent, or a number in `0..=1`; none is a path, a script or a setting,
//! so the version 1 rule (no files, scripts or configuration from a phone,
//! D236) still holds. The host checks each against its own state when it
//! runs it, exactly as it checks a version 1 command.
//!
//! Lists are cut to the bounds below before they are sent, so one message
//! stays well under a phone's comfort and the socket's write timeout.

use serde::{Deserialize, Serialize};

/// The most cues a playlist list carries.
pub const MAX_CUES: usize = 500;

/// The most library scenes a list carries.
pub const MAX_SCENES: usize = 1000;

/// The most presets a list carries.
pub const MAX_PRESETS: usize = 128;

/// The most favourite slots a list carries, and the highest slot an
/// [`Act::Fav`] may name.
pub const MAX_FAVS: usize = 32;

/// The most macros a list carries.
pub const MAX_MACROS: usize = 64;

/// The most palettes a list carries.
pub const MAX_PALETTES: usize = 128;

/// The most colours a palette's swatch is sent with.
pub const MAX_COLOURS: usize = 5;

/// The most scene thumbnails one [`crate::ClientMessage::Thumbs`] may ask
/// for (D767): about two screens of rows.
pub const MAX_THUMBS: usize = 24;

/// The most hosts a picker list carries.
pub const MAX_HOSTS: usize = 32;

/// The longest label (a scene, cue, preset or macro name) sent, in bytes.
pub const MAX_LABEL: usize = 120;

/// `text` cut to [`MAX_LABEL`] bytes on a character boundary.
pub fn label(text: &str) -> String {
    let mut end = text.len().min(MAX_LABEL);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default().to_string()
}

/// What a phone can pick from. Sent as [`crate::ServerMessage::Show`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShowLists {
    /// The loaded playlist's name, `None` with no playlist.
    pub playlist: Option<String>,
    /// Its cues in order; empty with no playlist.
    pub cues: Vec<Cue>,
    /// The scene library, in the library's order (an [`Act::Scene`] names
    /// an index into this).
    pub scenes: Vec<SceneItem>,
    /// The playing scene's presets by name.
    pub presets: Vec<String>,
    /// The favourite slots: each the label of what it holds, or `None` when
    /// empty. An [`Act::Fav`] names an index into this.
    pub favs: Vec<Option<String>>,
    /// The pinned, enabled performance macros.
    pub macros: Vec<MacroButton>,
    /// The palettes the output can be put into (D1346); absent from a host
    /// before them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub palettes: Vec<PaletteItem>,
}

impl ShowLists {
    /// Cuts every list and label to its bound.
    pub fn bounded(mut self) -> Self {
        self.playlist = self.playlist.as_deref().map(label);
        self.cues.truncate(MAX_CUES);
        for cue in &mut self.cues {
            cue.scene = label(&cue.scene);
            cue.section = cue.section.as_deref().map(label);
        }
        self.scenes.truncate(MAX_SCENES);
        for scene in &mut self.scenes {
            scene.name = label(&scene.name);
            if !scene.cover.iter().all(|c| valid_color(c)) {
                scene.cover = [String::from("#172033"), String::from("#253247")];
            }
        }
        self.presets.truncate(MAX_PRESETS);
        for preset in &mut self.presets {
            *preset = label(preset);
        }
        self.favs.truncate(MAX_FAVS);
        for fav in self.favs.iter_mut().flatten() {
            *fav = label(fav);
        }
        self.macros.truncate(MAX_MACROS);
        for button in &mut self.macros {
            button.name = label(&button.name);
            if button.color.as_deref().is_some_and(|c| !valid_color(c)) {
                button.color = None;
            }
        }
        self.palettes.truncate(MAX_PALETTES);
        for palette in &mut self.palettes {
            palette.name = label(&palette.name);
            palette.colours.retain(|c| valid_color(c));
            palette.colours.truncate(MAX_COLOURS);
        }
        self
    }
}

/// One library scene (D767).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneItem {
    /// Its name.
    pub name: String,
    /// The two `#rrggbb` colours of its generated cover art (D474), the
    /// desktop's for the same name, drawn while its picture loads or when it
    /// has none.
    pub cover: [String; 2],
    /// Whether it has a picture a [`crate::ClientMessage::Thumbs`] can fetch.
    pub picture: bool,
}

impl SceneItem {
    /// A scene named `name` with a neutral cover and no picture.
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_string(),
            cover: [String::from("#172033"), String::from("#253247")],
            picture: false,
        }
    }
}

/// One playlist cue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cue {
    /// The section it starts, if it starts one.
    pub section: Option<String>,
    /// The scene it plays.
    pub scene: String,
    /// How long it runs, when it is timed.
    pub length_ms: Option<u64>,
}

/// A pinned macro, as a pad.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MacroButton {
    /// The macro's id, for [`Act::Macro`].
    pub id: u32,
    /// Its name.
    pub name: String,
    /// Its colour as `#rrggbb`, if it has one.
    pub color: Option<String>,
}

/// A palette the output can be put into (D1346).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaletteItem {
    /// Its name, for [`Act::Palette`].
    pub name: String,
    /// Its colours as `#rrggbb`.
    pub colours: Vec<String>,
}

/// Whether `text` is a `#rrggbb` colour.
pub fn valid_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
}

/// The numbers that move. Sent as [`crate::ServerMessage::Live`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveState {
    /// The playing cue's index in [`ShowLists::cues`].
    pub cue: Option<u32>,
    /// The playing scene's index in [`ShowLists::scenes`].
    pub scene: Option<u32>,
    /// The preset last recalled on the playing scene.
    pub preset: Option<String>,
    /// The palette the output is in, when it is in one (D1346).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<String>,
    /// How far through the playing cue, `0..=1`, when it is timed.
    pub progress: Option<f32>,
    /// The tempo, when the audio has one.
    pub bpm: Option<f32>,
    /// The input level, `0..=1`.
    pub level: f32,
    /// The meta controls' stored values, `0..=1`.
    pub meta: MetaLevels,
}

/// The four meta controls a phone shows as faders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetaLevels {
    /// Output level.
    pub master: f32,
    /// Brightness (0.5 is as drawn).
    pub brightness: f32,
    /// Gain on audio levels and hits.
    pub reactivity: f32,
    /// Gain on audio clocks.
    pub speed: f32,
}

impl LiveState {
    /// Every float made finite and clamped into its range, and the preset
    /// name bounded, so a host's glitch never reaches a phone as `NaN`.
    pub fn sanitized(mut self) -> Self {
        let unit = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        self.progress = self.progress.map(unit);
        self.bpm = self
            .bpm
            .filter(|b| b.is_finite() && *b > 0.0 && *b < 1000.0);
        self.level = unit(self.level);
        self.meta = MetaLevels {
            master: unit(self.meta.master),
            brightness: unit(self.meta.brightness),
            reactivity: unit(self.meta.reactivity),
            speed: unit(self.meta.speed),
        };
        self.preset = self.preset.as_deref().map(label);
        self
    }
}

/// A meta control a phone may set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetaKey {
    /// Output level.
    Master,
    /// Brightness.
    Brightness,
    /// Gain on audio levels.
    Reactivity,
    /// Gain on audio clocks.
    Speed,
}

impl MetaKey {
    /// The meta bank's control name.
    pub fn control(self) -> &'static str {
        match self {
            Self::Master => "master",
            Self::Brightness => "brightness",
            Self::Reactivity => "reactivity",
            Self::Speed => "audio_speed",
        }
    }
}

/// An action that takes an argument (D763).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Act {
    /// Jump the playlist to cue `index`.
    Cue {
        /// An index into [`ShowLists::cues`].
        index: u32,
        /// The scene name the phone saw at `index` (D852). The host refuses
        /// the act when its list has moved since. Absent from an older page,
        /// which gets only the bounds check.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// The show revision the phone saw the list at (L-16). The host
        /// refuses the act when the cue list changed after it. Absent from
        /// an older page.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<u64>,
    },
    /// Load library scene `index`.
    Scene {
        /// An index into [`ShowLists::scenes`].
        index: u32,
        /// The scene name the phone saw at `index` (D852); see
        /// the cue act.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Recall the playing scene's preset `name`.
    Preset {
        /// One of [`ShowLists::presets`].
        name: String,
    },
    /// Put the output into the palette `name`, or into none (D1346).
    Palette {
        /// One of [`ShowLists::palettes`]; absent for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Recall favourite slot `slot`.
    Fav {
        /// An index into [`ShowLists::favs`].
        slot: u32,
        /// The show revision the phone saw the slots at; see the cue act.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<u64>,
    },
    /// Press (`down`) or release a pinned macro.
    Macro {
        /// A [`MacroButton::id`].
        id: u32,
        /// Pressed or released.
        down: bool,
    },
    /// Set a meta control's stored value.
    Meta {
        /// Which.
        key: MetaKey,
        /// `0..=1`.
        value: f32,
    },
}

impl Act {
    /// Whether the act's arguments are in bounds, before the host looks at
    /// its own state.
    pub fn valid(&self) -> bool {
        match self {
            Self::Cue { index, name, .. } => {
                (*index as usize) < MAX_CUES && name.as_ref().is_none_or(|n| n.len() <= MAX_LABEL)
            }
            Self::Scene { index, name } => {
                (*index as usize) < MAX_SCENES && name.as_ref().is_none_or(|n| n.len() <= MAX_LABEL)
            }
            Self::Preset { name } => !name.is_empty() && name.len() <= MAX_LABEL,
            Self::Palette { name } => name
                .as_ref()
                .is_none_or(|n| !n.is_empty() && n.len() <= MAX_LABEL),
            Self::Fav { slot, .. } => (*slot as usize) < MAX_FAVS,
            Self::Macro { .. } => true,
            Self::Meta { value, .. } => value.is_finite() && (0.0..=1.0).contains(value),
        }
    }

    /// A short name for the log.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Cue { .. } => "cue",
            Self::Scene { .. } => "scene",
            Self::Preset { .. } => "preset",
            Self::Palette { .. } => "palette",
            Self::Fav { .. } => "fav",
            Self::Macro { .. } => "macro",
            Self::Meta { .. } => "meta",
        }
    }
}

/// Another Strobe this host found on the LAN, for the picker (D764).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostEntry {
    /// Its computer's name.
    pub name: String,
    /// The address its answer came from (an IP literal).
    pub addr: String,
    /// Its remote's TCP port.
    pub port: u16,
    /// Whether this is the host that sent the list.
    pub this: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn acts_read_as_tagged_snake_case_and_are_bounded() -> Result<()> {
        let act: Act = serde_json::from_str(r#"{"kind":"meta","key":"master","value":0.5}"#)?;
        assert_eq!(
            act,
            Act::Meta {
                key: MetaKey::Master,
                value: 0.5
            },
            "a meta act"
        );
        assert!(act.valid(), "in range");
        for bad in [
            Act::Meta {
                key: MetaKey::Speed,
                value: 1.5,
            },
            Act::Meta {
                key: MetaKey::Speed,
                value: f32::NAN,
            },
            Act::Cue {
                index: MAX_CUES as u32,
                name: None,
                rev: None,
            },
            Act::Scene {
                index: 0,
                name: Some("x".repeat(MAX_LABEL + 1)),
            },
            Act::Fav {
                slot: MAX_FAVS as u32,
                rev: None,
            },
            Act::Preset {
                name: String::new(),
            },
            Act::Palette {
                name: Some(String::new()),
            },
            Act::Preset {
                name: "x".repeat(MAX_LABEL + 1),
            },
        ] {
            assert!(!bad.valid(), "{bad:?}");
        }
        assert_eq!(
            serde_json::from_str::<Act>(r#"{"kind":"scene","index":2}"#)?,
            Act::Scene {
                index: 2,
                name: None
            },
            "an older page names no scene and still parses"
        );
        assert_eq!(
            serde_json::from_str::<Act>(r#"{"kind":"cue","index":1,"name":"A"}"#)?,
            Act::Cue {
                index: 1,
                name: Some("A".into()),
                rev: None
            },
            "a newer page names it"
        );
        assert!(
            serde_json::from_str::<Act>(r#"{"kind":"load_file","path":"C:/x"}"#).is_err(),
            "only the listed acts parse"
        );
        assert!(
            serde_json::from_str::<Act>(r#"{"kind":"cue","index":1,"extra":2}"#).is_err(),
            "no extra fields"
        );
        Ok(())
    }

    #[test]
    fn lists_and_labels_are_cut_to_their_bounds() {
        let lists = ShowLists {
            playlist: Some("é".repeat(MAX_LABEL)),
            scenes: vec![SceneItem::named("s"); MAX_SCENES + 5],
            macros: vec![MacroButton {
                id: 1,
                name: "m".to_string(),
                color: Some("red".to_string()),
            }],
            ..ShowLists::default()
        }
        .bounded();
        assert_eq!(lists.scenes.len(), MAX_SCENES, "scenes cut");
        assert!(
            lists
                .playlist
                .as_deref()
                .is_some_and(|p| p.len() <= MAX_LABEL),
            "label cut on a character boundary"
        );
        assert_eq!(
            lists.macros.first().and_then(|m| m.color.clone()),
            None,
            "a colour that is not #rrggbb is dropped"
        );
    }

    #[test]
    fn live_numbers_are_made_finite_and_in_range() {
        let live = LiveState {
            progress: Some(f32::INFINITY),
            bpm: Some(f32::NAN),
            level: 3.0,
            meta: MetaLevels {
                master: -1.0,
                ..MetaLevels::default()
            },
            ..LiveState::default()
        }
        .sanitized();
        assert_eq!(live.progress, Some(0.0), "infinite progress");
        assert_eq!(live.bpm, None, "no NaN tempo");
        assert!((live.level - 1.0).abs() < f32::EPSILON, "level clamped");
        assert!(live.meta.master.abs() < f32::EPSILON, "master clamped");
    }

    #[test]
    fn meta_keys_name_the_meta_banks_controls() {
        for (key, name) in [
            (MetaKey::Master, "master"),
            (MetaKey::Brightness, "brightness"),
            (MetaKey::Reactivity, "reactivity"),
            (MetaKey::Speed, "audio_speed"),
        ] {
            assert_eq!(key.control(), name, "{key:?}");
        }
    }
}

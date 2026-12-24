// ============================================================================
// Module:       strobe_io::config
// Description:  The show-control file: OSC, MIDI and gamepad settings, the mappings,
//               the Performance Macros, the fav slots and the hotkeys, as one
//               tolerant JSON document in the data directory.
//
// Dependencies: serde, serde_json; crate::{mapping, macros}; strobe-scene
//               (FavSlots)
// ============================================================================

//! `show-control.json` (D170, D172).
//!
//! One file, written whole and atomically by the app's saver thread, read
//! once at start. It is *tolerant*, because it is the kind of file people
//! edit while a show is being built:
//!
//! - every field has a default, so a file may hold only what it changes;
//! - unknown keys are ignored, so an older build reads a newer file, and are
//!   written back as they were, so the newer build finds them again (D1266);
//! - a **mapping that does not parse** (an unknown source kind, a typo in a
//!   target) is skipped and reported, and the rest still load; the app keeps
//!   a `.bak` copy of the original before it ever writes over a file that
//!   had problems;
//! - a file that is not JSON at all loads as the defaults, with the reason.
//!
//! OSC is **off** until switched on (here, in the MAP pane or with
//! `--osc`), and binds to the loopback interface unless `all_interfaces`
//! says otherwise (D172).

use crate::macros::MacroSet;
use crate::mapping::Mapping;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use strobe_scene::preset::FavSlots;

/// The file's name in the data directory.
pub const FILE: &str = "show-control.json";

/// The default OSC port.
pub const DEFAULT_OSC_PORT: u16 = 9000;

/// The default port OSC feedback is sent to (TouchOSC's usual pairing with
/// a listener on 9000).
pub const DEFAULT_FEEDBACK_PORT: u16 = 9001;

/// The file format version.
const VERSION: u32 = 1;

/// The OSC listener's settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OscSettings {
    /// Listen at all.
    pub enabled: bool,
    /// The UDP port. `0` lets the system choose (tests do).
    pub port: u16,
    /// Listen on every interface instead of only this machine (D172).
    pub all_interfaces: bool,
    /// Answer the built-in `/strobe/...` addresses.
    pub builtin: bool,
    /// Send the show's state back out (D209). Off until switched on.
    pub feedback: bool,
    /// Where feedback goes: a host name or address.
    pub feedback_host: String,
    /// The port feedback goes to.
    pub feedback_port: u16,
}

impl Default for OscSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_OSC_PORT,
            all_interfaces: false,
            builtin: true,
            feedback: false,
            feedback_host: "127.0.0.1".to_string(),
            feedback_port: DEFAULT_FEEDBACK_PORT,
        }
    }
}

impl OscSettings {
    /// The address to bind: `127.0.0.1:port`, or `0.0.0.0:port` when
    /// `all_interfaces`.
    pub fn bind_addr(&self) -> SocketAddr {
        let ip = if self.all_interfaces {
            Ipv4Addr::UNSPECIFIED
        } else {
            Ipv4Addr::LOCALHOST
        };
        SocketAddr::new(IpAddr::V4(ip), self.port)
    }
}

/// The MIDI side's settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiSettings {
    /// Open MIDI input devices at all.
    pub enabled: bool,
    /// Device keys the operator switched off.
    pub disabled_devices: Vec<String>,
    /// Send each MIDI mapping's control back to its device, for motorised
    /// faders, LED rings and pad lights (D257). Off by default.
    pub feedback: bool,
}

impl Default for MidiSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled_devices: Vec::new(),
            feedback: false,
        }
    }
}

/// The game controllers' settings (D1320).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PadSettings {
    /// Listen to game controllers at all.
    pub enabled: bool,
    /// Keys of the pads the operator switched off.
    pub disabled_devices: Vec<String>,
}

impl Default for PadSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled_devices: Vec::new(),
        }
    }
}

/// Everything saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShowControl {
    /// The file format version.
    pub version: u32,
    /// OSC.
    pub osc: OscSettings,
    /// MIDI.
    pub midi: MidiSettings,
    /// Game controllers.
    pub gamepad: PadSettings,
    /// The mappings.
    pub mappings: Vec<Mapping>,
    /// The Performance Macros.
    pub macros: MacroSet,
    /// The fav slots.
    pub favs: FavSlots,
    /// Keyboard shortcut overrides: command id to chord text.
    pub hotkeys: BTreeMap<String, String>,
    /// Keys this build does not know, at the top and inside `osc`,
    /// `midi` and `gamepad`, as read: a newer build's settings, written back as they were
    /// (D1266, as D780 for `ui.toml`).
    #[serde(skip)]
    pub unknown: Object,
}

/// A JSON object.
pub type Object = serde_json::Map<String, serde_json::Value>;

/// The keys of `read` that `known` does not have, at the top and inside the
/// sections whose every key is a setting.
fn not_in(read: &Object, known: &Object) -> Object {
    const SECTIONS: [&str; 3] = ["osc", "midi", "gamepad"];
    let mut unknown = Object::new();
    for (key, value) in read {
        match known.get(key) {
            None => {
                unknown.insert(key.clone(), value.clone());
            }
            Some(serde_json::Value::Object(known)) if SECTIONS.contains(&key.as_str()) => {
                if let Some(read) = value.as_object() {
                    let inner = not_in(read, known);
                    if !inner.is_empty() {
                        unknown.insert(key.clone(), serde_json::Value::Object(inner));
                    }
                }
            }
            Some(_) => {}
        }
    }
    unknown
}

/// Adds the keys of `unknown` that `object` does not have, at any depth.
fn add_missing(object: &mut Object, unknown: &Object) {
    for (key, value) in unknown {
        match (object.get_mut(key), value) {
            (None, _) => {
                object.insert(key.clone(), value.clone());
            }
            (Some(serde_json::Value::Object(ours)), serde_json::Value::Object(theirs)) => {
                add_missing(ours, theirs);
            }
            (Some(_), _) => {}
        }
    }
}

impl Default for ShowControl {
    fn default() -> Self {
        Self {
            version: VERSION,
            osc: OscSettings::default(),
            midi: MidiSettings::default(),
            gamepad: PadSettings::default(),
            mappings: Vec::new(),
            macros: MacroSet::default(),
            favs: FavSlots::default(),
            hotkeys: BTreeMap::new(),
            unknown: Object::new(),
        }
    }
}

/// A file read, with what was wrong with it.
#[derive(Clone, Debug, Default)]
pub struct Loaded {
    /// What was usable.
    pub config: ShowControl,
    /// Why parts were not (empty for a clean file).
    pub problems: Vec<String>,
}

impl ShowControl {
    /// The file as pretty JSON, with the keys this build did not know put
    /// back where they were.
    pub fn to_text(&self) -> Result<String, serde_json::Error> {
        let mut text = if self.unknown.is_empty() {
            serde_json::to_string_pretty(self)?
        } else {
            let mut value = serde_json::to_value(self)?;
            if let Some(object) = value.as_object_mut() {
                add_missing(object, &self.unknown);
            }
            serde_json::to_string_pretty(&value)?
        };
        text.push('\n');
        Ok(text)
    }

    /// Reads a file's text, keeping what parses. A byte-order mark at the
    /// start is not text: Windows PowerShell and older Notepads write one
    /// when a person saves the file, and JSON has no place for it (D1186).
    pub fn from_text(text: &str) -> Loaded {
        let mut loaded = Loaded::default();
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let value: serde_json::Value = match serde_json::from_str(text) {
            Ok(value) => value,
            Err(error) => {
                loaded.problems.push(format!("not valid JSON: {error}"));
                return loaded;
            }
        };
        let serde_json::Value::Object(mut map) = value else {
            loaded
                .problems
                .push("the file is not a JSON object".to_string());
            return loaded;
        };
        let read = map.clone();
        let mappings = map.remove("mappings");
        // Each top-level field is read alone, so a bad one costs that field
        // and nothing else (D992).
        fn field<T: serde::de::DeserializeOwned + Default>(
            map: &mut serde_json::Map<String, serde_json::Value>,
            name: &str,
            problems: &mut Vec<String>,
        ) -> T {
            match map.remove(name) {
                None => T::default(),
                Some(value) => serde_json::from_value(value).unwrap_or_else(|error| {
                    problems.push(format!("{name}: {error}"));
                    T::default()
                }),
            }
        }
        let mut config = ShowControl {
            version: field::<Option<u32>>(&mut map, "version", &mut loaded.problems)
                .unwrap_or(VERSION),
            osc: field(&mut map, "osc", &mut loaded.problems),
            midi: field(&mut map, "midi", &mut loaded.problems),
            gamepad: field(&mut map, "gamepad", &mut loaded.problems),
            mappings: Vec::new(),
            macros: field(&mut map, "macros", &mut loaded.problems),
            favs: field(&mut map, "favs", &mut loaded.problems),
            hotkeys: BTreeMap::new(),
            unknown: Object::new(),
        };
        match map.remove("hotkeys") {
            Some(serde_json::Value::Object(entries)) => {
                for (id, chord) in entries {
                    match chord {
                        serde_json::Value::String(chord) => {
                            config.hotkeys.insert(id, chord);
                        }
                        serde_json::Value::Null
                        | serde_json::Value::Bool(_)
                        | serde_json::Value::Number(_)
                        | serde_json::Value::Array(_)
                        | serde_json::Value::Object(_) => {
                            loaded.problems.push(format!("hotkey {id}: not text"))
                        }
                    }
                }
            }
            Some(_) => loaded.problems.push("hotkeys: not an object".to_string()),
            None => {}
        }
        match mappings {
            Some(serde_json::Value::Array(items)) => {
                for (index, item) in items.into_iter().enumerate() {
                    match serde_json::from_value::<Mapping>(item) {
                        Ok(mapping) => config.mappings.push(mapping),
                        Err(error) => loaded
                            .problems
                            .push(format!("mapping {}: {error}", index + 1)),
                    }
                }
            }
            Some(_) => loaded.problems.push("mappings: not a list".to_string()),
            None => {}
        }
        config.favs.pad();
        config.macros.repair();
        if let Ok(serde_json::Value::Object(known)) = serde_json::to_value(&config) {
            config.unknown = not_in(&read, &known);
        }
        // Kept, not dropped (D713); said, so a person knows why it is broken.
        for kept in config.macros.unreadable() {
            loaded.problems.push(format!(
                "macro {}: {} (kept as written)",
                kept.at + 1,
                kept.reason
            ));
        }
        loaded.config = config;
        loaded
    }

    /// Reads the file at `path`. A missing file is the defaults with no
    /// problem; an unreadable one is the defaults with the reason.
    pub fn load(path: &Path) -> Loaded {
        match read_text(path) {
            Ok(text) => Self::from_text(&text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Loaded::default(),
            Err(error) => Loaded {
                config: Self::default(),
                problems: vec![format!("{}: {error}", path.display())],
            },
        }
    }
}

/// Reads the file as text. UTF-16 with its byte-order mark, which Windows
/// PowerShell's `>` writes, is decoded (D1203); anything else that is not
/// UTF-8 fails with words that say what to do.
fn read_text(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    let invalid = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, why.to_string());
    let big_endian = match bytes.get(..2) {
        Some([0xFF, 0xFE]) => false,
        Some([0xFE, 0xFF]) => true,
        Some(_) | None => {
            return String::from_utf8(bytes)
                .map_err(|_| invalid("it is not UTF-8 text; save it again as UTF-8 in an editor"));
        }
    };
    let units: Vec<u16> = bytes
        .get(2..)
        .unwrap_or_default()
        .chunks(2)
        .filter_map(|pair| match pair {
            [a, b] if big_endian => Some(u16::from_be_bytes([*a, *b])),
            [a, b] => Some(u16::from_le_bytes([*a, *b])),
            _ => None,
        })
        .collect();
    String::from_utf16(&units)
        .map_err(|_| invalid("it is UTF-16 that does not decode; save it again as UTF-8"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_saved_as_utf_16_keeps_everything() -> Result<()> {
        let config = sample();
        let mut bytes = vec![0xFF, 0xFE];
        for unit in config.to_text()?.encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
        let dir = std::env::temp_dir().join(format!("strobe-io-utf16-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("show-control.json");
        std::fs::write(&path, bytes)?;
        let loaded = ShowControl::load(&path);
        std::fs::write(&path, b"{\"hotkeys\": {\"caf\xe9\": \"Q\"}}")?;
        let latin = ShowControl::load(&path);
        std::fs::remove_dir_all(&dir)?;
        assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
        assert_eq!(loaded.config, config, "every mapping and setting is read");
        assert!(
            latin
                .problems
                .iter()
                .any(|why| why.contains("save it again as UTF-8")),
            "a file in another encoding says what to do: {:?}",
            latin.problems
        );
        Ok(())
    }
    use crate::event::Source;
    use crate::macros::Macro;
    use crate::target::Target;
    use anyhow::Result;
    use strobe_scene::preset::Fav;

    fn sample() -> ShowControl {
        let mut config = ShowControl::default();
        config.osc.enabled = true;
        config.osc.port = 9100;
        config.midi.disabled_devices = vec!["Thru".into()];
        config.mappings.push(Mapping::new(
            Source::MidiCc {
                device: Some("nanoKONTROL2".into()),
                channel: 1,
                controller: 0,
            },
            Target::control("speed"),
        ));
        config
            .macros
            .add(Macro::new("Speed", Target::control("speed")));
        config.favs.set(
            0,
            Fav {
                scene: "04-voronoi".into(),
                preset: Some("slow".into()),
            },
        );
        config
            .hotkeys
            .insert("toggle_blackout".into(), "Ctrl+B".into());
        config
    }

    #[test]
    fn the_whole_file_round_trips() -> Result<()> {
        let config = sample();
        let loaded = ShowControl::from_text(&config.to_text()?);
        assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
        assert_eq!(loaded.config, config, "round trip");
        Ok(())
    }

    #[test]
    fn an_empty_object_is_the_defaults_and_osc_is_off_on_loopback() {
        let loaded = ShowControl::from_text("{}");
        assert!(loaded.problems.is_empty(), "clean");
        let osc = &loaded.config.osc;
        assert!(!osc.enabled, "off until switched on");
        assert_eq!(
            osc.bind_addr().to_string(),
            "127.0.0.1:9000",
            "loopback, 9000"
        );
        assert!(loaded.config.midi.enabled, "MIDI on");
    }

    #[test]
    fn all_interfaces_is_an_explicit_choice() {
        let osc = OscSettings {
            all_interfaces: true,
            port: 9001,
            ..OscSettings::default()
        };
        assert_eq!(
            osc.bind_addr().to_string(),
            "0.0.0.0:9001",
            "every interface"
        );
    }

    #[test]
    fn a_bad_mapping_is_skipped_and_named_and_the_rest_load() -> Result<()> {
        let text = r#"{
            "mappings": [
                { "source": { "kind": "osc", "address": "/a" }, "target": { "kind": "meta", "name": "hue" } },
                { "source": { "kind": "telepathy" }, "target": { "kind": "meta", "name": "hue" } },
                { "source": { "kind": "osc", "address": "/b" }, "target": { "kind": "command", "id": "next_scene" } }
            ],
            "osc": { "enabled": true }
        }"#;
        let loaded = ShowControl::from_text(text);
        assert_eq!(loaded.config.mappings.len(), 2, "two good ones");
        assert_eq!(
            loaded.problems.len(),
            1,
            "one problem: {:?}",
            loaded.problems
        );
        assert!(
            loaded.problems[0].starts_with("mapping 2:"),
            "{}",
            loaded.problems[0]
        );
        assert!(loaded.config.osc.enabled, "other settings survive");
        Ok(())
    }

    #[test]
    fn unknown_keys_are_ignored_and_junk_loads_as_defaults_with_the_reason() {
        let newer = ShowControl::from_text(
            r#"{ "from_the_future": 1, "osc": { "port": 9500, "later": true } }"#,
        );
        assert!(newer.problems.is_empty(), "unknown keys are fine");
        assert_eq!(newer.config.osc.port, 9500, "known keys read");
        for junk in ["", "{ nope", "[1,2]", "42"] {
            let loaded = ShowControl::from_text(junk);
            assert_eq!(
                loaded.config,
                ShowControl::default(),
                "{junk:?} -> defaults"
            );
            assert!(!loaded.problems.is_empty(), "{junk:?} says why");
        }
    }

    #[test]
    fn a_newer_builds_keys_are_written_back() -> Result<()> {
        let text = r#"{"version": 2, "osc": {"port": 9100, "laser": true}, "hologram": 3,
            "gamepad": {"rumble": 1},
            "hotkeys": {"blackout": 4}, "mappings": [{"source": 1}]}"#;
        let written: serde_json::Value =
            serde_json::from_str(&ShowControl::from_text(text).config.to_text()?)?;
        let at = |pointer: &str| written.pointer(pointer).cloned();
        assert_eq!(at("/hologram"), Some(3.into()), "a whole unknown setting");
        assert_eq!(at("/osc/laser"), Some(true.into()), "one inside a section");
        assert_eq!(at("/gamepad/rumble"), Some(1.into()), "in every section");
        assert_eq!(at("/osc/port"), Some(9100.into()), "beside the known ones");
        assert_eq!(at("/version"), Some(2.into()), "the newer version number");
        assert_eq!(at("/hotkeys/blackout"), None, "a bad value is not one");
        Ok(())
    }

    #[test]
    fn a_wrongly_typed_setting_loses_that_setting_but_not_the_rest() {
        let text = r#"{ "osc": { "port": "nine thousand" },
            "mappings": [ { "source": { "kind": "osc", "address": "/a" }, "target": { "kind": "cue", "number": 2 } } ] }"#;
        let loaded = ShowControl::from_text(text);
        assert_eq!(loaded.config.mappings.len(), 1, "mapping kept");
        assert!(
            loaded.problems.iter().any(|p| p.starts_with("osc:")),
            "{:?}",
            loaded.problems
        );
    }

    #[test]
    fn a_missing_file_is_quietly_the_defaults() {
        let loaded = ShowControl::load(Path::new("/definitely/not/here/show-control.json"));
        assert!(loaded.problems.is_empty(), "first run is not a problem");
        assert_eq!(loaded.config, ShowControl::default(), "defaults");
    }

    #[test]
    fn fav_slots_and_macro_ids_are_repaired_on_load() {
        let loaded = ShowControl::from_text(
            r#"{ "favs": { "slots": [] },
                 "macros": { "macros": [
                    { "name": "A", "target": { "kind": "control", "name": "a" } },
                    { "name": "B", "target": { "kind": "control", "name": "b" } } ] } }"#,
        );
        assert_eq!(
            loaded.config.favs.iter().count(),
            strobe_scene::preset::FAV_SLOTS,
            "padded"
        );
        let ids: Vec<u32> = loaded.config.macros.all().iter().map(|m| m.id).collect();
        assert_eq!(ids.len(), 2, "two macros");
        assert!(
            ids[0] != ids[1] && ids.iter().all(|i| *i > 0),
            "unique ids: {ids:?}"
        );
    }
    #[test]
    fn an_unreadable_macro_is_kept_and_costs_nothing_else() -> Result<()> {
        let text = r#"{ "osc": { "enabled": true, "port": 9100 },
             "macros": { "macros": [
                { "id": 1, "name": "A", "target": { "kind": "control", "name": "a" } },
                { "id": 2, "name": "Laser", "target": { "kind": "laser" } } ], "next_id": 2 } }"#;
        let loaded = ShowControl::from_text(text);
        assert_eq!(loaded.config.osc.port, 9100, "the rest of the file is read");
        assert_eq!(loaded.config.macros.len(), 1, "the readable macro");
        assert_eq!(
            loaded.config.macros.unreadable().len(),
            1,
            "the unreadable one kept"
        );
        assert!(
            loaded.problems.iter().any(|p| p.starts_with("macro 2:")),
            "and said: {:?}",
            loaded.problems
        );
        let again = ShowControl::from_text(&loaded.config.to_text()?);
        assert_eq!(again.config, loaded.config, "a save and a load keep it");
        Ok(())
    }

    #[test]
    fn a_file_saved_with_a_byte_order_mark_keeps_everything() -> Result<()> {
        // What Windows PowerShell's `Set-Content -Encoding UTF8` and an older
        // Notepad write when a person edits the file by hand.
        let config = sample();
        let loaded = ShowControl::from_text(&format!("\u{feff}{}", config.to_text()?));
        assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
        assert_eq!(
            loaded.config, config,
            "the mappings, macros, favs and keys are all read"
        );
        Ok(())
    }

    #[test]
    fn a_bad_field_costs_that_field_only() {
        let text = r#"{ "osc": { "port": "x" }, "midi": { "enabled": true },
            "hotkeys": { "a": "Ctrl+A", "b": 5 }, "favs": 7 }"#;
        let loaded = ShowControl::from_text(text);
        assert!(loaded.config.midi.enabled, "midi kept");
        assert_eq!(loaded.config.hotkeys.len(), 1, "the good hotkey kept");
        for name in ["osc:", "hotkey b:", "favs:"] {
            assert!(
                loaded.problems.iter().any(|p| p.starts_with(name)),
                "{name} reported: {:?}",
                loaded.problems
            );
        }
    }

    #[test]
    fn pad_mappings_round_trip_and_wait_for_a_pad_that_is_not_there() -> Result<()> {
        use crate::gamepad::{AxisMode, PadAxis, PadButton};
        let mut config = ShowControl::default();
        for axis in PadAxis::ALL {
            let source = Source::PadAxis {
                device: Some("Xbox Controller".into()),
                axis,
            };
            config
                .mappings
                .push(Mapping::new(source, Target::control("speed")));
        }
        for button in PadButton::ALL {
            let source = Source::PadButton {
                device: None,
                button,
            };
            config
                .mappings
                .push(Mapping::new(source, Target::command("next_scene")));
        }
        config.mappings[0].axis = Some(AxisMode::Position);
        config.mappings[1].speed = 1.5;
        config.mappings[1].dead_zone = Some(0.3);
        config.gamepad.disabled_devices.push("Old pad".into());
        let text = config.to_text()?;
        let loaded = ShowControl::from_text(&text);
        assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
        assert_eq!(loaded.config, config, "everything comes back");
        assert_eq!(loaded.config.to_text()?, text, "and is written the same");
        // The names in the file are a promise to every show already saved.
        for part in [
            r#""kind": "pad_axis""#,
            r#""axis": "left_x""#,
            r#""kind": "pad_button""#,
            r#""button": "d_pad_right""#,
            r#""axis": "position""#,
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        assert_eq!(
            text.matches("dead_zone").count(),
            1,
            "defaults are left out"
        );
        // A file from before pads has them on.
        let old = ShowControl::from_text(r#"{ "midi": { "enabled": false } }"#);
        assert!(old.config.gamepad.enabled, "on");
        Ok(())
    }
}

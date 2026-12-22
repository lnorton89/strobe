// ============================================================================
// Module:       upgrade (integration test)
// Description:  The files v0.6.0 wrote, read by this build: every setting,
//               mapping, cue, preset, projector and paired phone is still
//               there, also when the file starts with a byte-order mark.
//
// Dependencies: anyhow, serde_json, toml; strobe_app::prefs, strobe_io,
//               strobe_playlist, strobe_projector, strobe_remote,
//               strobe_scene
// ============================================================================

//! Upgrading from v0.6.0 loses nothing (D1185, D1186).
//!
//! `fixtures/v0.6.0/` was written by v0.6.0's own code, checked out at its
//! tag, with every setting moved off its default. Each test reads one file
//! with today's code, writes it back as the app would, and compares: every
//! value v0.6.0 wrote must be in what this build writes, unchanged. What a
//! release retired on purpose is named where it is skipped.
//!
//! The next release adds its own folder beside this one; these files stay.

use anyhow::{Context as _, Result, anyhow};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The folder of v0.6.0's files.
fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("v0.6.0")
}

/// One fixture's text.
fn fixture(name: &str) -> Result<String> {
    let path = fixtures().join(name);
    std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))
}

/// The same text as Notepad or PowerShell 5 saves it.
fn with_mark(text: &str) -> String {
    format!("\u{feff}{text}")
}

/// A scratch folder of this test's own.
fn scratch(tag: &str) -> Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("strobe-upgrade-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Every value in `old` that `new` does not hold unchanged, as paths. A key
/// `new` adds is fine: a newer build has more to say. Numbers compare by
/// value, so `1` and `1.0` are the same setting.
fn lost(old: &Value, new: &Value, path: &str, skip: &[&str], out: &mut Vec<String>) {
    if skip.contains(&path) {
        return;
    }
    match (old, new) {
        (Value::Object(old), Value::Object(new)) => {
            for (key, value) in old {
                let here = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                match new.get(key) {
                    Some(now) => lost(value, now, &here, skip, out),
                    None if skip.contains(&here.as_str()) => {}
                    None => out.push(format!("{here} is gone (was {value})")),
                }
            }
        }
        (Value::Array(old), Value::Array(new)) => {
            if old.len() != new.len() {
                out.push(format!(
                    "{path} had {} entries, has {}",
                    old.len(),
                    new.len()
                ));
                return;
            }
            for (index, (value, now)) in old.iter().zip(new).enumerate() {
                lost(value, now, &format!("{path}[{index}]"), skip, out);
            }
        }
        (Value::Number(a), Value::Number(b)) => {
            if a.as_f64() != b.as_f64() {
                out.push(format!("{path} was {a}, is {b}"));
            }
        }
        (old, new) => {
            if old != new {
                out.push(format!("{path} was {old}, is {new}"));
            }
        }
    }
}

/// [`lost`] over two whole files.
fn losses(old: &Value, new: &Value, skip: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    lost(old, new, "", skip, &mut out);
    out
}

/// TOML text as the same tree JSON makes, so one comparison serves both.
fn toml_tree(text: &str) -> Result<Value> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    Ok(toml::from_str::<Value>(text)?)
}

/// The `[sharing]` keys v0.6.0 wrote, which the senders list replaced
/// (D1075); the test of the senders says where each went.
const RETIRED_SHARING: &[&str] = &[
    "sharing.spout",
    "sharing.spout_name",
    "sharing.spout_clean",
    "sharing.spout_clean_name",
    "sharing.ndi",
    "sharing.ndi_name",
    "sharing.ndi_groups",
    "sharing.ndi_fps",
];

/// Reads `text` as `ui.toml` and gives back what this build would write.
fn ui_round_trip(text: &str) -> Result<(strobe_app::prefs::Prefs, String)> {
    let (prefs, dropped) = strobe_app::prefs::Prefs::parse(text).map_err(|e| anyhow!(e))?;
    assert!(
        dropped.is_empty(),
        "nothing in v0.6.0's file is refused: {dropped:?}"
    );
    let written = prefs.to_text().map_err(|e| anyhow!(e))?;
    Ok((prefs, written))
}

#[test]
fn every_setting_in_v0_6_0s_ui_toml_is_kept() -> Result<()> {
    use strobe_app::senders::{SenderKind, SenderSource};
    let old = fixture("ui.toml")?;
    for (how, text) in [
        ("as written", old.clone()),
        ("with a mark", with_mark(&old)),
    ] {
        let (prefs, written) = ui_round_trip(&text)?;
        let gone = losses(&toml_tree(&old)?, &toml_tree(&written)?, RETIRED_SHARING);
        assert!(
            gone.is_empty(),
            "{how}: settings lost or changed: {gone:#?}"
        );
        // The three senders v0.6.0 had, each with its name and its picture.
        let senders: Vec<_> = prefs
            .sharing
            .senders
            .iter()
            .map(|s| (s.kind, s.name.as_str(), s.source, s.enabled))
            .collect();
        assert_eq!(
            senders,
            vec![
                (SenderKind::Spout, "Main Room", SenderSource::Show, true),
                (
                    SenderKind::Spout,
                    "Main Room Clean",
                    SenderSource::Clean,
                    true
                ),
                (SenderKind::Ndi, "Strobe NDI", SenderSource::Show, true),
            ],
            "{how}: the senders"
        );
        let ndi = prefs
            .sharing
            .senders
            .iter()
            .find(|s| s.kind == SenderKind::Ndi)
            .ok_or_else(|| anyhow!("no NDI sender"))?;
        assert_eq!(ndi.ndi_groups, "stage,foh", "{how}: the NDI groups");
        assert_eq!(ndi.ndi_fps, 30, "{how}: the NDI frame rate");
        assert_eq!(prefs.sharing.size, Some([1280, 720]), "{how}: the size");
        // What v0.6.0 did not have starts as it behaved then.
        assert_eq!(prefs.fades.manual, "cut", "{how}: a hand load still cuts");
        assert!(
            prefs.fades.blackout_seconds == 0.0,
            "{how}: blackout is still at once"
        );
        // A second start reads what the first wrote and changes nothing.
        let (again, rewritten) = ui_round_trip(&written)?;
        assert_eq!(again, prefs, "{how}: the second load is the first");
        assert_eq!(rewritten, written, "{how}: and writes the same file");
    }
    Ok(())
}

#[test]
fn a_sender_that_was_renamed_or_on_is_kept_and_an_untouched_one_is_not_listed() -> Result<()> {
    use strobe_app::senders::SenderKind;
    // Spout on under its default name, NDI off but renamed to "Booth".
    let (prefs, written) = ui_round_trip(&fixture("ui-renamed.toml")?)?;
    let senders: Vec<_> = prefs
        .sharing
        .senders
        .iter()
        .map(|s| (s.kind, s.name.as_str(), s.enabled))
        .collect();
    assert_eq!(
        senders,
        vec![
            (SenderKind::Spout, "Strobe", true),
            (SenderKind::Ndi, "Booth", false)
        ],
        "the one that was on and the one that was named: {written}"
    );
    // Nobody touched sharing: nothing to list, and nothing else moves.
    let old = fixture("ui-defaults.toml")?;
    let (prefs, written) = ui_round_trip(&old)?;
    assert!(
        prefs.sharing.senders.is_empty(),
        "three senders that were off under their first names are not senders"
    );
    let gone = losses(&toml_tree(&old)?, &toml_tree(&written)?, RETIRED_SHARING);
    assert!(gone.is_empty(), "settings lost or changed: {gone:#?}");
    Ok(())
}

#[test]
fn every_mapping_macro_fav_and_key_in_v0_6_0s_show_control_is_kept() -> Result<()> {
    let old = fixture("show-control.json")?;
    for (how, text) in [
        ("as written", old.clone()),
        ("with a mark", with_mark(&old)),
    ] {
        let loaded = strobe_io::ShowControl::from_text(&text);
        assert!(
            loaded.problems.is_empty(),
            "{how}: nothing is refused: {:?}",
            loaded.problems
        );
        assert_eq!(loaded.config.mappings.len(), 9, "{how}: all nine mappings");
        let written = loaded.config.to_text()?;
        let gone = losses(
            &serde_json::from_str(&old)?,
            &serde_json::from_str(&written)?,
            &[],
        );
        assert!(gone.is_empty(), "{how}: lost or changed: {gone:#?}");
    }
    Ok(())
}

#[test]
fn v0_6_0s_playlist_opens_and_its_resume_point_still_names_it() -> Result<()> {
    let dir = scratch("playlist")?;
    let old = fixture("lobby.toml")?;
    for (how, text) in [
        ("as written", old.clone()),
        ("with a mark", with_mark(&old)),
    ] {
        let path = dir.join("lobby.toml");
        std::fs::write(&path, &text)?;
        let playlist = strobe_playlist::file::load(&path).map_err(|e| anyhow!("{how}: {e}"))?;
        let saved = dir.join("saved.toml");
        strobe_playlist::file::save(&playlist, &saved).map_err(|e| anyhow!("{how}: {e}"))?;
        let gone = losses(
            &toml_tree(&old)?,
            &toml_tree(&std::fs::read_to_string(&saved)?)?,
            &[],
        );
        assert!(gone.is_empty(), "{how}: lost or changed: {gone:#?}");

        let resume = dir.join("resume.toml");
        let point_text = fixture("resume.toml")?;
        std::fs::write(
            &resume,
            if how == "as written" {
                point_text
            } else {
                with_mark(&point_text)
            },
        )?;
        let point =
            strobe_playlist::ResumePoint::load(&resume).map_err(|e| anyhow!("{how}: {e}"))?;
        assert_eq!(
            point.identity,
            strobe_playlist::resolve::identity(&playlist),
            "{how}: the point is still this playlist's, so the show resumes"
        );
        assert_eq!(
            (point.section, point.cue, point.pass),
            (1, 0, 3),
            "{how}: at the cue it was on"
        );
        assert!(point.offset == 37.5, "{how}: and the second it was at");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn v0_6_0s_projectors_load_with_their_ports_and_passwords() -> Result<()> {
    let dir = scratch("projectors")?;
    let old = fixture("projectors.json")?;
    for (how, text) in [
        ("as written", old.clone()),
        ("with a mark", with_mark(&old)),
    ] {
        let path = dir.join("projectors.json");
        std::fs::write(&path, &text)?;
        let config = strobe_projector::config::Config::read_or_default(&path)
            .map_err(|e| anyhow!("{how}: {e}"))?;
        let saved = dir.join("saved.json");
        config.save(&saved)?;
        let gone = losses(
            &serde_json::from_str(&old)?,
            &serde_json::from_str(&std::fs::read_to_string(&saved)?)?,
            &[],
        );
        assert!(gone.is_empty(), "{how}: lost or changed: {gone:#?}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn v0_6_0s_presets_load_with_every_value() -> Result<()> {
    let dir = scratch("presets")?;
    let scene = fixtures().join("scene.synScene");
    let (all, problems) = strobe_scene::preset::load_all(&scene);
    assert!(problems.is_empty(), "none is refused: {problems:?}");
    assert_eq!(all.len(), 2, "both presets");
    for name in ["slow", "before-d578"] {
        let preset =
            strobe_scene::preset::load(&scene, name).map_err(|e| anyhow!("{name}: {e}"))?;
        let saved =
            strobe_scene::preset::save(&dir, &preset).map_err(|e| anyhow!("{name}: {e}"))?;
        let old = fixture(&format!("scene.synScene/presets/{name}.json"))?;
        // The second is in the format from before D578, which v0.6.0 also
        // converted on reading: its meta values are renamed and rescaled.
        let skip: &[&str] = if name == "slow" {
            &[]
        } else {
            &["meta", "meta_format"]
        };
        let gone = losses(
            &serde_json::from_str(&old)?,
            &serde_json::from_str(&std::fs::read_to_string(&saved)?)?,
            skip,
        );
        assert!(gone.is_empty(), "{name}: lost or changed: {gone:#?}");
        assert_eq!(
            preset.meta_format,
            strobe_scene::preset::META_FORMAT,
            "{name}: in today's meta format"
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn a_phone_paired_with_v0_6_0_is_still_paired() -> Result<()> {
    let old = fixture("remote-clients.json")?;
    // The token the phone holds: v0.6.0 gave it out and has seen it once.
    let token = fixture("first-token.txt")?;
    for (how, text) in [
        ("as written", old.clone()),
        ("with a mark", with_mark(&old)),
    ] {
        let dir = scratch(&format!("clients-{}", how.len()))?;
        let file = dir.join(strobe_remote::clients::CLIENTS_FILE);
        std::fs::write(&file, &text)?;
        let (clients, problem) = strobe_remote::clients::Clients::load(&dir);
        assert!(problem.is_none(), "{how}: the file is read: {problem:?}");
        let listed = clients.list();
        assert_eq!(listed.len(), 2, "{how}: both pairings");
        assert!(
            listed
                .iter()
                .any(|c| c.name.as_deref() == Some("Front of house")),
            "{how}: with the phone's name"
        );
        assert!(
            clients.authenticate(token.trim()).is_some(),
            "{how}: and the phone's token still opens the door"
        );
        assert!(
            !dir.join(format!("{}.bad", strobe_remote::clients::CLIENTS_FILE))
                .exists(),
            "{how}: nothing was set aside"
        );
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

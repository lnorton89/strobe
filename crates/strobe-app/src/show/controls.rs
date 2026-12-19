// ============================================================================
// Module:       strobe_app::show::controls
// Description:  The active scene's control targets as text, kept beside the
//               resume point so a restart brings back a faded master.
//
// Dependencies: crate::session (Targets), serde, toml
// ============================================================================

//! Control targets in the resume file (P-12).
//!
//! The resume point says which cue was playing; this says what the operator
//! had done to its controls: a master faded to 0, a hue turned. It is a
//! second file, `resume-controls.toml`, written by the resume thread, and it
//! names the scene so targets saved for one scene are never put into
//! another. A file that does not read is ignored.

use crate::session::Targets;
use serde::{Deserialize, Serialize};
use strobe_scene::control::def::{MAX_DIMENSIONS, Values};

#[derive(Serialize, Deserialize)]
struct Saved {
    scene: String,
    #[serde(default)]
    controls: Vec<Entry>,
    #[serde(default)]
    meta: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    index: usize,
    values: Vec<f32>,
}

fn entries(from: &[(usize, Values)]) -> Vec<Entry> {
    from.iter()
        .filter(|(_, values)| values.iter().all(|v| v.is_finite()))
        .map(|(index, values)| Entry {
            index: *index,
            values: values.to_vec(),
        })
        .collect()
}

fn values(from: Vec<Entry>) -> Vec<(usize, Values)> {
    from.into_iter()
        .filter(|entry| entry.values.len() == MAX_DIMENSIONS)
        .filter(|entry| entry.values.iter().all(|v| v.is_finite()))
        .map(|entry| {
            let mut out: Values = [0.0; MAX_DIMENSIONS];
            out.copy_from_slice(&entry.values);
            (entry.index, out)
        })
        .collect()
}

/// `targets` of the scene named `scene`, as TOML text.
pub fn encode(scene: &str, targets: &Targets) -> Option<String> {
    let saved = Saved {
        scene: scene.to_string(),
        controls: entries(&targets.scene),
        meta: entries(&targets.meta),
    };
    toml::to_string(&saved).ok()
}

/// The scene name and targets in `text`; `None` if it does not read.
pub fn decode(text: &str) -> Option<(String, Targets)> {
    let saved: Saved = toml::from_str(text).ok()?;
    Some((
        saved.scene,
        Targets {
            scene: values(saved.controls),
            meta: values(saved.meta),
        },
    ))
}

/// Reads the saved targets at `path`, if there are any.
pub fn load(path: &std::path::Path) -> Option<(String, Targets)> {
    decode(&std::fs::read_to_string(path).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    #[test]
    fn targets_round_trip_with_their_scene_name() -> Result<()> {
        let targets = Targets {
            scene: vec![(2, [0.5, 0.0, 0.0])],
            meta: vec![(0, [0.0, 0.0, 0.0]), (3, [1.0, 0.25, 0.5])],
        };
        let text = encode("Tunnel", &targets).ok_or_else(|| anyhow!("no text"))?;
        let (name, back) = decode(&text).ok_or_else(|| anyhow!("did not read"))?;
        assert_eq!(name, "Tunnel", "the scene is named");
        assert_eq!(back, targets, "the targets come back as saved");
        Ok(())
    }

    #[test]
    fn nonsense_is_ignored() {
        assert!(decode("not = [toml").is_none(), "broken text reads as none");
        let short = "scene = \"x\"\n[[controls]]\nindex = 1\nvalues = [0.5]\n";
        let kept = decode(short).map(|(_, t)| t.scene.len());
        assert_eq!(kept, Some(0), "an entry of the wrong width is dropped");
    }
}

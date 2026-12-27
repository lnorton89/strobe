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
//! another. A file that does not read is ignored. What the controls react
//! to is kept beside the targets (D1222); a file from before that says
//! nothing about it. Controls the operator took from a cue's recorded moves
//! are named too, so the replay leaves them alone after a restart (D1307).

use crate::session::Targets;
use serde::{Deserialize, Serialize};
use strobe_scene::control::Reaction;
use strobe_scene::control::def::{MAX_DIMENSIONS, Values};
use strobe_scene::preset::SavedReaction;

#[derive(Serialize, Deserialize)]
struct Saved {
    scene: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    taken: Vec<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    meta_taken: Vec<usize>,
    /// The palette the output was in, `none` for none (D1272); absent in a
    /// file from before palettes. Ahead of the tables, as TOML needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    palette: Option<String>,
    #[serde(default)]
    controls: Vec<Entry>,
    #[serde(default)]
    meta: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reactions: Option<Vec<Reacting>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    meta_reactions: Option<Vec<Reacting>>,
}

/// One control's reaction. One that does not read (a newer Strobe's) is
/// dropped alone, like an odd entry of the targets.
#[derive(Serialize, Deserialize)]
struct Reacting {
    index: usize,
    reaction: SavedReaction,
}

fn reacting(from: &[(usize, Reaction)]) -> Vec<Reacting> {
    from.iter()
        .map(|(index, reaction)| Reacting {
            index: *index,
            reaction: SavedReaction::Known(*reaction),
        })
        .collect()
}

fn reactions(from: Vec<Reacting>) -> Vec<(usize, Reaction)> {
    from.into_iter()
        .filter_map(|entry| match entry.reaction {
            SavedReaction::Known(reaction) => Some((entry.index, reaction)),
            SavedReaction::Other(_) => None,
        })
        .collect()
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
        palette: targets.palette.clone(),
        controls: entries(&targets.scene),
        meta: entries(&targets.meta),
        reactions: targets.reactions.as_deref().map(reacting),
        meta_reactions: targets.meta_reactions.as_deref().map(reacting),
        taken: targets.taken.clone(),
        meta_taken: targets.meta_taken.clone(),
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
            reactions: saved.reactions.map(reactions),
            meta_reactions: saved.meta_reactions.map(reactions),
            taken: saved.taken,
            meta_taken: saved.meta_taken,
            palette: saved.palette,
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
    use strobe_scene::control::react::{Axes, Rate, Shape, Source};

    #[test]
    fn targets_round_trip_with_their_scene_name() -> Result<()> {
        let targets = Targets {
            scene: vec![(2, [0.5, 0.0, 0.0])],
            meta: vec![(0, [0.0, 0.0, 0.0]), (3, [1.0, 0.25, 0.5])],
            reactions: Some(vec![
                (1, wobble(Rate::Beats(4.0), 0.5)),
                (2, wobble(Rate::Hz(0.5), -0.25)),
            ]),
            meta_reactions: Some(Vec::new()),
            taken: vec![2],
            meta_taken: vec![0, 3],
            palette: Some("Ember".to_string()),
        };
        let text = encode("Tunnel", &targets).ok_or_else(|| anyhow!("no text"))?;
        let (name, back) = decode(&text).ok_or_else(|| anyhow!("did not read"))?;
        assert_eq!(name, "Tunnel", "the scene is named");
        assert_eq!(back, targets, "the targets come back as saved");
        Ok(())
    }

    fn wobble(rate: Rate, amount: f32) -> Reaction {
        Reaction {
            source: Source::Lfo {
                shape: Shape::Sine,
                rate,
                both: amount < 0.0,
            },
            attack: 0.0,
            release: 0.5,
            amount,
            axes: Axes::Y,
            step: None,
        }
    }

    #[test]
    fn a_file_from_before_reactions_leaves_the_scenes_own_alone() -> Result<()> {
        let old = "scene = \"x\"\n[[controls]]\nindex = 1\nvalues = [0.5, 0.0, 0.0]\n";
        let (_, targets) = decode(old).ok_or_else(|| anyhow!("did not read"))?;
        assert_eq!(targets.reactions, None, "it says nothing of them");
        assert_eq!(targets.palette, None, "nor of a palette");
        let newer = "scene = \"x\"\n[[reactions]]\nindex = 0\nreaction = { on = \"tide\" }\n";
        let (_, targets) = decode(newer).ok_or_else(|| anyhow!("did not read"))?;
        assert_eq!(targets.reactions, Some(Vec::new()), "an odd one is dropped");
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

// ============================================================================
// Module:       strobe_app::onair
// Description:  Which scenes were on the output when the graphics context was
//               lost, whom a loss with several of them may be counted against,
//               and what the operator is told about it.
//
// Dependencies: none
// ============================================================================

//! Losses with more than one scene on the output (D1175).
//!
//! A crossfade, a hand load's fade and a staged scene mixed in over a playlist
//! all have two scenes on the GPU at once, and only the playing one was looked
//! at. A scene that hung while it faded out was never set aside: it reset the
//! GPU once on every loop of the playlist, all night, and the scene fading in
//! took the blame.
//!
//! Such a loss cannot name one scene, so it is a **suspicion** against each
//! ([`Shared`]). What tells them apart comes after it:
//!
//! - a scene that has since been drawn [`CLEARED_AFTER`] past the point of its
//!   own clock at which the loss found it did not hang there, and that
//!   suspicion of it ends. The healthy scene of the pair plays on after the
//!   recovery and is cleared in seconds; the one that hangs never gets past;
//! - at the next loss, the one scene there with an earlier loss or a standing
//!   suspicion is set aside ([`crate::recovery::Culprits::lost_on_air`]);
//! - when that is still two or more, nobody is set aside, and they are kept
//!   off the output together from then on ([`Shared::apart`]): a cut instead of
//!   a fade, so the next loss finds one of them alone.

/// How far past the point of a loss a scene's own clock must get, drawn, to be
/// cleared of it. Longer than a frame that made up for a stall (a second) and
/// than the frames a GPU can hold unfinished.
pub const CLEARED_AFTER: f32 = 3.0;

/// A scene stays on the list this many frames after it was last drawn: the
/// GPU works through a queue, and the frame that notices a hang comes after
/// it. As many as the timer ring holds.
const LINGER_FRAMES: u64 = 4;

/// The scenes drawn to the output lately, with their own clocks.
#[derive(Debug, Clone, Default)]
pub struct OnAir {
    scenes: Vec<Drawn>,
}

#[derive(Debug, Clone)]
struct Drawn {
    name: String,
    clock: f32,
    frame: u64,
}

impl OnAir {
    /// `name` was drawn to the output in `frame`, its clock at `clock`.
    /// Allocates only for a scene that has just come on.
    pub fn drawn(&mut self, name: &str, clock: f32, frame: u64) {
        match self.scenes.iter_mut().find(|scene| scene.name == name) {
            Some(scene) => {
                scene.clock = clock;
                scene.frame = frame;
            }
            None => self.scenes.push(Drawn {
                name: name.to_string(),
                clock,
                frame,
            }),
        }
    }

    /// `frame` is done: scenes that left the output a while ago are let go.
    pub fn end_frame(&mut self, frame: u64) {
        self.scenes
            .retain(|scene| scene.frame.saturating_add(LINGER_FRAMES) >= frame);
    }

    /// The scenes a loss now finds on the output, `playing` first, each with
    /// its clock.
    #[must_use]
    pub fn at_loss(&self, playing: Option<&str>) -> Vec<(String, f32)> {
        let clock = |name: &str| {
            self.scenes
                .iter()
                .find(|scene| scene.name == name)
                .map_or(0.0, |scene| scene.clock)
        };
        playing
            .map(|name| (name.to_string(), clock(name)))
            .into_iter()
            .chain(
                self.scenes
                    .iter()
                    .filter(|scene| Some(scene.name.as_str()) != playing)
                    .map(|scene| (scene.name.clone(), scene.clock)),
            )
            .collect()
    }
}

/// The losses that found several scenes on the output, and what is left of
/// each suspicion.
#[derive(Debug, Clone, Default)]
pub struct Shared {
    /// One list a loss: the scenes not cleared of it, with their clocks then.
    losses: Vec<Vec<(String, f32)>>,
    /// Pairs that are not mixed any more.
    apart: Vec<(String, String)>,
}

impl Shared {
    /// Records a loss with `scenes` on the output.
    pub fn add(&mut self, scenes: &[(String, f32)]) {
        self.losses.push(scenes.to_vec());
    }

    /// How many losses `name` is still suspected of.
    #[must_use]
    pub fn against(&self, name: &str) -> u32 {
        let count = self
            .losses
            .iter()
            .filter(|loss| loss.iter().any(|(scene, _)| scene == name))
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    /// Whether any suspicion stands, so that the frames need watching.
    #[must_use]
    pub fn any(&self) -> bool {
        !self.losses.is_empty()
    }

    /// `name` was drawn with its clock at `clock`, by a GPU that is finishing
    /// frames: it is cleared of the losses it has got past.
    pub fn survived(&mut self, name: &str, clock: f32) {
        for loss in &mut self.losses {
            loss.retain(|(scene, at)| scene != name || clock <= at + CLEARED_AFTER);
        }
        self.losses.retain(|loss| !loss.is_empty());
    }

    /// `name` was found to be the cause: the losses it was at are explained,
    /// and whoever was there with it is free of them.
    pub fn explained_by(&mut self, name: &str) {
        self.losses
            .retain(|loss| !loss.iter().any(|(scene, _)| scene == name));
    }

    /// Keeps every two of `names` off the output together from here on.
    pub fn keep_apart(&mut self, names: &[&str]) {
        for (at, one) in names.iter().enumerate() {
            for other in names.iter().skip(at + 1) {
                if !self.apart(one, other) {
                    self.apart.push(((*one).to_string(), (*other).to_string()));
                }
            }
        }
    }

    /// Whether `one` and `other` are not to be mixed.
    #[must_use]
    pub fn apart(&self, one: &str, other: &str) -> bool {
        self.apart
            .iter()
            .any(|(a, b)| (a == one && b == other) || (a == other && b == one))
    }

    /// The pairs not to be mixed.
    #[must_use]
    pub fn pairs(&self) -> &[(String, String)] {
        &self.apart
    }
}

/// Whom a loss was put down to, for the operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told {
    /// Nobody: no scene was up, or another program did it.
    Nobody,
    /// The one scene on the output, for the first time.
    Once(String),
    /// The scene that is set aside for the rest of the run.
    SetAside(String),
    /// It could be any of several, said with where each was ([`places`]).
    Several(String),
    /// A scene that was being made ready and not shown.
    MadeReady {
        /// Its name.
        scene: String,
        /// It is left out for the rest of the run.
        set_aside: bool,
    },
}

/// `scenes`, each where it was: on the output, or, for the one that was
/// `previewed`, in the preview (D1182).
#[must_use]
pub fn places(scenes: &[String], previewed: Option<&str>) -> String {
    let (preview, output): (Vec<&str>, Vec<&str>) = scenes
        .iter()
        .map(String::as_str)
        .partition(|name| Some(*name) == previewed);
    let output = (!output.is_empty()).then(|| format!("{} on the output", output.join(" and ")));
    let preview = preview.first().map(|name| format!("{name} in the preview"));
    [output, preview]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" and ")
}

/// The operator's sentences after a recovery, in plain words: what happened and
/// to which scene first, since the banner is one line, then what Strobe does
/// about it. `seconds` is how long the picture was away once Strobe acted;
/// `playlist` is whether one is playing, whose cues are passed over.
#[must_use]
pub fn recovered_text(told: &Told, seconds: f64, playlist: bool) -> String {
    let passed_over = if playlist {
        "; its cue is passed over"
    } else {
        ""
    };
    match told {
        Told::Nobody => {
            format!("The graphics card stopped, and Strobe recovered in {seconds:.1} s.")
        }
        Told::Once(scene) => format!(
            "The graphics card stopped while {scene} played, and Strobe recovered in \
             {seconds:.1} s. If it happens with {scene} again, {scene} is set aside for the rest \
             of this run."
        ),
        Told::SetAside(scene) => format!(
            "{scene} stopped the graphics card. Strobe recovered in {seconds:.1} s and set it \
             aside for the rest of this run{passed_over}."
        ),
        Told::Several(scenes) => format!(
            "The graphics card stopped with {scenes}, and Strobe recovered in {seconds:.1} s. \
             It is not clear yet which of them caused it; if it happens again, the one that did \
             is set aside."
        ),
        Told::MadeReady {
            scene,
            set_aside: true,
        } => format!(
            "{scene} stopped the graphics card while it was being made ready. Strobe recovered in \
             {seconds:.1} s and set it aside for the rest of this run{passed_over}."
        ),
        Told::MadeReady {
            scene,
            set_aside: false,
        } => format!(
            "The graphics card stopped while {scene} was being made ready, and Strobe recovered \
             in {seconds:.1} s. {scene} still plays when it is its turn."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(scenes: &[(String, f32)]) -> Vec<&str> {
        scenes.iter().map(|(name, _)| name.as_str()).collect()
    }

    #[test]
    fn a_scene_that_left_the_output_lingers_for_the_frames_still_in_the_queue() {
        let mut on_air = OnAir::default();
        on_air.drawn("out", 25.0, 100);
        on_air.drawn("in", 1.0, 100);
        on_air.end_frame(100);
        for frame in 101..=104 {
            on_air.drawn("in", 1.1, frame);
            on_air.end_frame(frame);
            assert_eq!(
                names(&on_air.at_loss(Some("in"))),
                ["in", "out"],
                "frame {frame}: the playing scene first"
            );
        }
        on_air.drawn("in", 1.2, 105);
        on_air.end_frame(105);
        assert_eq!(
            on_air.at_loss(Some("in")),
            [("in".to_string(), 1.2)],
            "then it is alone, at its own clock"
        );
        assert_eq!(
            names(&on_air.at_loss(Some("next"))),
            ["next", "in"],
            "a cue in its first frame has not been drawn yet"
        );
    }

    #[test]
    fn the_operator_is_told_in_plain_words() {
        let scene = || "Seven".to_string();
        let once = recovered_text(&Told::Once(scene()), 0.42, true);
        assert!(
            once.starts_with(
                "The graphics card stopped while Seven played, and Strobe recovered in 0.4 s."
            ) && once.contains("again, Seven is set aside"),
            "the first loss: {once}"
        );
        let aside = recovered_text(&Told::SetAside(scene()), 0.3, true);
        assert!(
            aside.starts_with("Seven stopped the graphics card. Strobe recovered in 0.3 s")
                && aside.contains("set it aside for the rest of this run")
                && aside.contains("its cue is passed over"),
            "the second: {aside}"
        );
        assert!(
            !recovered_text(&Told::SetAside(scene()), 0.3, false).contains("cue"),
            "with no playlist there is no cue"
        );
        let several = recovered_text(
            &Told::Several(places(&["Seven".to_string(), "Eight".to_string()], None)),
            0.3,
            true,
        );
        assert!(
            several.contains("stopped with Seven and Eight on the output"),
            "a fade: {several}"
        );
        assert_eq!(
            places(&["Seven".to_string(), "Eight".to_string()], Some("Eight")),
            "Seven on the output and Eight in the preview",
            "each where it was"
        );
        for told in [
            Told::Nobody,
            Told::Once(scene()),
            Told::SetAside(scene()),
            Told::Several(places(&[scene()], None)),
            Told::MadeReady {
                scene: scene(),
                set_aside: true,
            },
            Told::MadeReady {
                scene: scene(),
                set_aside: false,
            },
        ] {
            let text = recovered_text(&told, 0.3, true);
            for jargon in ["context", "driver", "GPU", "reset", "quarantin", "backend"] {
                assert!(!text.contains(jargon), "`{jargon}` in: {text}");
            }
        }
    }
}

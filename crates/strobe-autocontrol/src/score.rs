// ============================================================================
// Module:       strobe_autocontrol::score
// Description:  Measures what each candidate does to the picture: renders a
//               few fixed frames headless with each value nudged and scores
//               the image difference.
//
// Dependencies: strobe-gfx (player, headless context), strobe-scene (controls, audio)
// ============================================================================

//! Scoring by measured effect.
//!
//! A pattern that *looks* like a control is not necessarily one: the `0.3`
//! in `TIME * 0.3` may sit in a branch that is never taken, or scale a
//! term that is clamped away. The only honest test is to change it and look.
//!
//! ## How
//!
//! Every candidate has already been rewritten into a uniform (see
//! [`crate::rewrite`]), so the scene is **compiled once** with all of them as
//! controls, and a probe is just a different uniform value: no recompile per
//! candidate. For the baseline and each nudge the [`Rig`]
//!
//! 1. resets history (`ScenePlayer::restart` clears every pass target to
//!    black, so feedback starts from the same place every time);
//! 2. builds a fresh `ControlBank`, so speed integrators restart at zero;
//! 3. renders [`ScoreOptions::frames`] frames at fixed times with the
//!    synthetic audio track and reads the last [`ScoreOptions::capture`].
//!
//! Everything in that list is a pure function of the scene and the options,
//! so two runs on one machine give identical numbers.
//!
//! ## The score
//!
//! The mean absolute difference per colour channel between the baseline and
//! the nudged frames, in `0..1` (0.01 is one percent of full scale, averaged
//! over every pixel). A candidate is nudged down and up ([`nudges`]) and its
//! score is the larger of the two. A nudge that turns a lit picture entirely
//! black marks the candidate [`Broken`]: a slider that can black out the
//! output is a hazard, not a control.
//!
//! ## A little at a time
//!
//! A [`Rig`] is built in two steps ([`Rig::begin`], then
//! [`PendingRig::finish`] once [`PendingRig::ready`] says the driver is done)
//! and [`Probing`] renders one probe per [`Probing::step`], so a host with one
//! context and nothing else to run on (the browser, D558) can draw its own
//! frames in between. [`Rig::new`] and [`measure`] run them to the end.
//! Nothing here touches the default framebuffer, and the player binds what
//! it draws with before every draw, so a live scene on the same context is
//! not disturbed.

use crate::candidate::{Candidate, ValueType};
use std::rc::Rc;
use strobe_gfx::gl::Gl;
use strobe_gfx::{
    AudioTextures, Caps, FrameInputs, Mouse, Options, PendingPlayer, PlayerError, ScenePlayer,
};
use strobe_scene::SceneFolder;
use strobe_scene::assemble::ExtraType;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::{ControlBank, ControlDef};
use strobe_scene::synthetic;

/// A scene's `script.js`, running for one probe: the host gives it the
/// frame's inputs and takes back the values of the uniforms it publishes.
///
/// The engine cannot run JavaScript itself (it builds for the browser, where
/// QuickJS does not, D558), so a host that can hands it one of these. Without
/// one a script's uniforms stay at zero, and a picture the script drives
/// does not move with a literal.
pub trait ScriptFeed {
    /// Runs the script's frame at `time` and returns its uniforms' values,
    /// in the order of the `extras` the feed was made for. The script may
    /// write `controls`. The first call is the scene's load frame.
    fn frame(
        &mut self,
        time: f32,
        dt: f32,
        frame: u64,
        audio: &[f32],
        controls: &mut ControlBank,
    ) -> &[[f32; 4]];

    /// Whether the script has thrown, timed out or been switched off since
    /// it started, so what it published cannot be trusted.
    fn faulted(&self) -> bool;
}

/// Starts a scene's script for one probe: `controls` are the probe's bank
/// (the names the script may write) and `extras` the uniforms the shaders
/// were compiled with, in upload order. `None` when the script cannot start.
pub type ScriptFactory =
    Rc<dyn Fn(&ControlBank, &[(String, ExtraType)]) -> Option<Box<dyn ScriptFeed>>>;

/// What the renderer measures with.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct ScoreOptions {
    /// Render size. Small on purpose: this runs at import time, not per frame.
    pub size: [i32; 2],
    /// Frames rendered per probe, counting the ones before capture.
    pub frames: u32,
    /// How many of the last frames are read back and compared.
    pub capture: u32,
    /// Seconds of scene time between frames.
    pub dt: f32,
    /// The least mean difference (0..1) that counts as visible.
    pub threshold: f32,
    /// The fraction of the strongest candidate's score under which another
    /// is weak (D259), if it is also under [`WEAK_CEILING`]: next to a
    /// knob that repaints the screen, one that moves a pixel is noise on
    /// the panel.
    pub relative: f32,
}

impl Default for ScoreOptions {
    fn default() -> Self {
        Self {
            size: [160, 90],
            frames: 10,
            capture: 2,
            dt: 0.2,
            threshold: 0.003,
            relative: 0.05,
        }
    }
}

/// Why scoring could not run.
#[derive(Debug, thiserror::Error)]
pub enum ScoreError {
    /// The scene (or its rewrite) did not compile.
    #[error("{0}")]
    Player(#[from] PlayerError),
    /// The scene's controls could not form a bank.
    #[error("{0}")]
    Scene(#[from] strobe_scene::SceneError),
    /// The driver raised an error flag while rendering.
    #[error("GL error 0x{0:x}")]
    Gl(u32),
}

/// A candidate at or above this score (one percent of full scale) is never
/// weak, however strong the scene's best is: T26's tiny-effect controls
/// were all under it (D259).
pub const WEAK_CEILING: f32 = 0.01;

/// The score under which a candidate is weak next to the scene's `best`.
pub fn weak_floor(best: f32, options: &ScoreOptions) -> f32 {
    (best * options.relative).min(WEAK_CEILING)
}

/// The date every probe renders at (`strobe_Date`: year, month 0..11, day,
/// seconds since midnight), so a scene that shows the time is deterministic.
const FIXED_DATE: [f32; 4] = [2026.0, 0.0, 1.0, 43_200.0];

/// A rendered probe: the captured frames, RGBA8, top row first.
pub type Frames = Vec<Vec<u8>>;

/// A scene compiled once, ready to render probes.
pub struct Rig {
    gl: Gl,
    player: ScenePlayer,
    controls: Vec<ControlDef>,
    transitions: Vec<f32>,
    options: ScoreOptions,
    /// Starts the scene's script for each probe, when the host can run one.
    script: Option<ScriptFactory>,
    /// A probe's script could not start or faulted while it ran.
    script_failed: bool,
}

/// A [`Rig`] whose shaders the driver is still building (D555, D558).
pub struct PendingRig {
    gl: Gl,
    pending: PendingPlayer,
    controls: Vec<ControlDef>,
    transitions: Vec<f32>,
    options: ScoreOptions,
}

impl PendingRig {
    /// Whether [`Self::finish`] will not wait on the driver. Always true on
    /// a driver that does not compile in the background.
    pub fn ready(&self) -> bool {
        self.pending.ready(&self.gl)
    }

    /// Reads how the build went and allocates the targets, waiting for the
    /// driver if it is not done.
    pub fn finish(self, caps: &Caps) -> Result<Rig, ScoreError> {
        /// How long a rig waits for its scene's first `MEDIA` picture.
        const MEDIA_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
        let mut player = self.pending.finish(&self.gl, caps)?;
        // A scene's own `MEDIA` decodes on a thread; without waiting, a probe
        // would read black or the picture depending on the disk's speed, and
        // a host that hands the picture over at once (the browser, D840)
        // would measure something else. Only the first picture is awaited,
        // and only for so long: a still is then whole, and a video or a
        // folder of pictures does not stall every rig for its whole decode.
        player.finish_first_media(MEDIA_WAIT);
        // The wall clock would make a scene that reads the date render
        // differently from one probe to the next.
        player.set_date(FIXED_DATE);
        Ok(Rig {
            gl: self.gl,
            player,
            controls: self.controls,
            transitions: self.transitions,
            options: self.options,
            script: None,
            script_failed: false,
        })
    }
}

impl Rig {
    /// Compiles `folder` and gets ready to render it at `options.size`.
    pub fn new(
        gl: &Gl,
        caps: &Caps,
        folder: &SceneFolder,
        options: ScoreOptions,
    ) -> Result<Self, ScoreError> {
        Self::begin(gl, caps, folder, options)?.finish(caps)
    }

    /// Hands `folder`'s shaders to the driver and returns without waiting
    /// for them where the driver compiles in the background.
    pub fn begin(
        gl: &Gl,
        caps: &Caps,
        folder: &SceneFolder,
        options: ScoreOptions,
    ) -> Result<PendingRig, ScoreError> {
        // Context creation can leave a stale error flag that is not ours.
        gl.clear_errors();
        // A script's uniforms are declared (at zero) so a scripted scene
        // compiles without running its script (D259).
        let extras = crate::script::uniforms(folder);
        let pending =
            ScenePlayer::begin(gl, caps, folder, options.size, Options::default(), &extras)?;
        Ok(PendingRig {
            gl: gl.clone(),
            pending,
            controls: folder.def.controls.clone(),
            transitions: folder
                .def
                .transition_uniforms
                .iter()
                .map(|t| t.initial)
                .collect(),
            options,
        })
    }

    /// Gives `IMAGES` entry `index` the picture in `encoded`: a host with no
    /// scene folder behind it holds its pictures itself (D554, D558). A
    /// picture that does not decode reads black, as it does when played.
    pub fn replace_image(&mut self, index: usize, encoded: &[u8]) {
        if let Err(error) = self.player.replace_image(index, encoded) {
            log::warn!("image {index} while measuring: {error}");
        }
    }

    /// Gives `CUBEMAPS` entry `index` its faces, each by the path the entry
    /// writes (D840). Faces that do not cut into a cube read black, as they
    /// do when played.
    pub fn replace_cubemap(&mut self, index: usize, faces: &[(String, Vec<u8>)]) {
        let face = |path: &str| {
            faces
                .iter()
                .find(|(name, _)| name == path)
                .map(|(_, bytes)| bytes.clone())
        };
        if let Err(error) = self.player.replace_cubemap(index, face) {
            log::warn!("cube map {index} while measuring: {error}");
        }
    }

    /// Shows the still picture in `encoded` behind `syn_Media`, as the scene's
    /// `MEDIA` (D840). A picture that does not decode reads black.
    pub fn replace_media_still(&mut self, encoded: &[u8]) {
        if let Err(error) = self.player.replace_media_still(encoded) {
            log::warn!("MEDIA while measuring: {error}");
        }
    }

    /// Runs the scene's script for every probe, through `factory`, so the
    /// uniforms it publishes are live as they are when the scene plays.
    pub fn set_script(&mut self, factory: ScriptFactory) {
        self.script = Some(factory);
    }

    /// Whether a probe's script could not start or faulted: what it drew
    /// cannot be trusted to show the script's own picture.
    pub fn script_failed(&self) -> bool {
        self.script_failed
    }

    /// Renders one probe: every control at its default except `overrides`
    /// (control index, raw component values).
    pub fn render(&mut self, overrides: &[(usize, Vec<f32>)]) -> Result<Frames, ScoreError> {
        // Every pass target is cleared, `FIXED_SIZE` and literal-size passes
        // included (a resize keeps those, D287), so history from the
        // previous probe cannot leak in.
        self.player.restart()?;

        let mut bank = ControlBank::new(self.controls.clone())?;
        for (index, values) in overrides {
            bank.set(*index, None, values);
        }
        let mut feed = match &self.script {
            Some(factory) => {
                let started = factory(&bank, self.player.extras());
                self.script_failed |= started.is_none();
                started
            }
            None => None,
        };
        let mut audio = vec![0.0; SCALARS.len()];
        // Synesthesia's spectrum width, as the analyser uses (D269).
        let mut spectrum = vec![[0.0_f32; 4]; 1024];
        let mut trail = vec![[0.0_f32; 4]; 256];
        let mut captured = Vec::new();
        let frames = self.options.frames.max(1);
        let first_capture = frames.saturating_sub(self.options.capture.max(1));
        for frame in 0..frames {
            let time = frame as f32 * self.options.dt;
            synthetic::fill(time, &mut audio);
            synthetic::fill_textures(time, &mut spectrum, &mut trail, 4.0);
            self.player.upload_audio(&AudioTextures {
                spectrum: &spectrum,
                level_trail: &trail,
                // Resampled from the synthetic spectrum: deterministic, and
                // what an imported shader's audio channel reads without a
                // live capture (D112).
                shadertoy: None,
            });
            if let Some(feed) = feed.as_mut() {
                let values = feed.frame(time, self.options.dt, u64::from(frame), &audio, &mut bank);
                self.player.set_script_uniforms(values);
            }
            self.player.render(&FrameInputs {
                time,
                frame: u64::from(frame),
                mouse: Mouse::default(),
                audio: &audio,
                controls: &bank,
                transitions: &self.transitions,
            });
            if frame >= first_capture {
                captured.push(self.player.read_output());
            }
            bank.tick(self.options.dt);
        }
        if feed.as_ref().is_some_and(|feed| feed.faulted()) {
            self.script_failed = true;
        }
        match self.gl.error() {
            Some(code) => Err(ScoreError::Gl(code)),
            None => Ok(captured),
        }
    }
}

/// Mean absolute difference per colour channel between two sets of frames,
/// in `0..1`. Alpha is ignored: the output is composited opaque.
pub fn difference(a: &Frames, b: &Frames) -> f32 {
    let mut sum = 0_u64;
    let mut count = 0_u64;
    for (left, right) in a.iter().zip(b.iter()) {
        for (px_a, px_b) in left.as_chunks::<4>().0.iter().zip(right.as_chunks::<4>().0) {
            for channel in 0..3 {
                sum += u64::from(px_a[channel].abs_diff(px_b[channel]));
                count += 1;
            }
        }
    }
    if count == 0 {
        0.0
    } else {
        sum as f32 / (count as f32 * 255.0)
    }
}

/// `renders` from the one nearest the rest to the one farthest from it, as
/// indices: ordered by the sum of each one's [`difference`] from the others,
/// ties by position. A render a driver got wrong for a few pixels is the
/// last, so the first is what the scene mostly draws (D875).
pub fn nearest_first(renders: &[Frames]) -> Vec<usize> {
    let mut sums: Vec<(usize, f32)> = renders
        .iter()
        .enumerate()
        .map(|(at, left)| {
            let total = renders
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != at)
                .map(|(_, right)| difference(left, right))
                .sum();
            (at, total)
        })
        .collect();
    sums.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    sums.into_iter().map(|(at, _)| at).collect()
}

/// The largest [`difference`] between any two of `renders`: how far one scene
/// at one setting wanders from render to render. Zero for a pure function of
/// time, and for fewer than two renders.
pub fn spread(renders: &[Frames]) -> f32 {
    let mut widest = 0.0_f32;
    for (at, left) in renders.iter().enumerate() {
        for right in renders.iter().skip(at + 1) {
            widest = widest.max(difference(left, right));
        }
    }
    widest
}

/// Whether every captured pixel is black.
pub fn is_black(frames: &Frames) -> bool {
    frames.iter().all(|frame| {
        frame
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| px[..3].iter().all(|c| *c == 0))
    })
}

/// The values to try for a candidate: one lower and one higher than its
/// default, each a different value from it and inside its range.
///
/// Floats go to half and one and a half times the default; integers to
/// those rounded; a colour to half brightness and halfway to white.
pub fn nudges(candidate: &Candidate) -> Vec<Vec<f32>> {
    let (lo, hi) = {
        let a = candidate.min.first().copied().unwrap_or(0.0);
        let b = candidate.max.first().copied().unwrap_or(1.0);
        (a.min(b), a.max(b))
    };
    let default = candidate.default.clone();
    let mut out: Vec<Vec<f32>> = Vec::new();
    match candidate.value_type {
        ValueType::Float => {
            let x = default.first().copied().unwrap_or(0.0);
            out.push(vec![(x * 0.5).clamp(lo, hi)]);
            out.push(vec![(x * 1.5).clamp(lo, hi)]);
        }
        ValueType::Int | ValueType::Count => {
            let x = default.first().copied().unwrap_or(0.0);
            out.push(vec![(x * 0.5).round().clamp(lo, hi)]);
            out.push(vec![(x * 1.5).round().clamp(lo, hi)]);
        }
        ValueType::Colour => {
            out.push(default.iter().map(|c| c * 0.5).collect());
            out.push(default.iter().map(|c| c + (1.0 - c) * 0.5).collect());
        }
    }
    out.retain(|values| *values != default);
    out
}

/// What was measured for one candidate.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Measure {
    /// The larger of the two nudge differences, `0..1`.
    pub score: f32,
    /// The difference when nudged down.
    pub low: f32,
    /// The difference when nudged up.
    pub high: f32,
    /// Set when a nudge blacked out a lit picture.
    pub broken: Option<Broken>,
}

/// How a nudge ruined the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Broken {
    /// The nudged render was entirely black while the baseline was lit (what
    /// a NaN or an infinity looks like once it reaches an 8-bit output).
    Black,
}

/// How many times the default picture is drawn before probing (D875): the
/// one the others most resemble is the baseline, and the next nearest is a
/// second baseline for a nudge that needs confirming.
const BASELINE_RENDERS: usize = 3;

/// A nudge whose first render looked visible, kept while it is drawn again.
struct Retry {
    score: f32,
    black: bool,
}

/// One candidate to measure: its nudges and its control's index.
struct Probe {
    nudges: Vec<Vec<f32>>,
    control: usize,
}

/// Measuring a list of candidates one render at a time: the baseline, then
/// each nudge of each candidate, as [`measure`] does in one call.
pub struct Probing {
    probes: Vec<Probe>,
    /// The default picture, rendered [`BASELINE_RENDERS`] times.
    baselines: Vec<Frames>,
    /// Indices into `baselines`, nearest the rest first, once all are drawn.
    order: Vec<usize>,
    /// A nudge that looked visible, awaiting a second opinion.
    retry: Option<Retry>,
    lit: bool,
    /// The candidate being measured.
    at: usize,
    /// Its next nudge.
    nudge: usize,
    scores: Vec<f32>,
    broken: Option<Broken>,
    measures: Vec<Measure>,
}

impl Probing {
    /// Ready to measure `probes`: `(candidate, index of its control in the
    /// folder)`.
    pub fn new(probes: &[(&Candidate, usize)]) -> Self {
        Self {
            probes: probes
                .iter()
                .map(|(candidate, control)| Probe {
                    nudges: nudges(candidate),
                    control: *control,
                })
                .collect(),
            baselines: Vec::with_capacity(BASELINE_RENDERS),
            order: Vec::new(),
            retry: None,
            lit: false,
            at: 0,
            nudge: 0,
            scores: Vec::new(),
            broken: None,
            measures: Vec::with_capacity(probes.len()),
        }
    }

    /// How many candidates are measured.
    pub fn done(&self) -> usize {
        self.at
    }

    /// How many there are.
    pub fn total(&self) -> usize {
        self.probes.len()
    }

    /// Renders the next probe. `true` when every candidate is measured.
    pub fn step(&mut self, rig: &mut Rig) -> Result<bool, ScoreError> {
        if self.baselines.len() < BASELINE_RENDERS {
            self.baselines.push(rig.render(&[])?);
            if self.baselines.len() == BASELINE_RENDERS {
                self.order = nearest_first(&self.baselines);
                let lit = self.baseline(0).is_some_and(|frames| !is_black(frames));
                self.lit = lit;
                return Ok(self.settle());
            }
            return Ok(false);
        }
        let Some(probe) = self.probes.get(self.at) else {
            return Ok(self.settle());
        };
        let Some(values) = probe.nudges.get(self.nudge) else {
            return Ok(self.settle());
        };
        let overrides = [(probe.control, values.clone())];
        let frames = rig.render(&overrides)?;
        let black = self.lit && is_black(&frames);
        // The baseline here is the render the others most resemble.
        let score = self
            .baseline(0)
            .map_or(0.0, |baseline| difference(baseline, &frames));
        match self.retry.take() {
            None if score > rig.options.threshold || black => {
                // A picture that looks changed is drawn again against
                // another baseline, and the smaller difference stands: a
                // driver that gets a few pixels wrong on one render in
                // some must not make a dead control look alive (D875).
                self.retry = Some(Retry { score, black });
            }
            None => self.record(score, black),
            Some(first) => {
                let again = self
                    .baseline(1)
                    .map_or(0.0, |baseline| difference(baseline, &frames));
                self.record(first.score.min(again), first.black && black);
            }
        }
        Ok(self.settle())
    }

    /// Baseline `rank`: 0 is the render the others most resemble.
    fn baseline(&self, rank: usize) -> Option<&Frames> {
        self.order
            .get(rank)
            .and_then(|index| self.baselines.get(*index))
    }

    /// Takes a nudge's score, and moves on to the next one.
    fn record(&mut self, score: f32, black: bool) {
        if black {
            self.broken = Some(Broken::Black);
        }
        self.scores.push(score);
        self.nudge += 1;
    }

    /// Records every candidate whose nudges are all done (one may have
    /// none). `true` when no candidate is left.
    fn settle(&mut self) -> bool {
        while let Some(probe) = self.probes.get(self.at) {
            if self.nudge < probe.nudges.len() {
                return false;
            }
            let low = self.scores.first().copied().unwrap_or(0.0);
            let high = self.scores.get(1).copied().unwrap_or(0.0);
            self.measures.push(Measure {
                score: low.max(high),
                low,
                high,
                broken: self.broken.take(),
            });
            self.scores.clear();
            self.nudge = 0;
            self.at += 1;
        }
        true
    }

    /// One [`Measure`] per probe, in order, and the baseline frames the
    /// differences were taken against.
    pub fn finish(self) -> (Vec<Measure>, Frames) {
        let baseline = self
            .order
            .first()
            .and_then(|index| self.baselines.into_iter().nth(*index))
            .unwrap_or_default();
        (self.measures, baseline)
    }
}

/// Measures every probe: `(candidate, index of its control in the folder)`.
///
/// Returns one [`Measure`] per probe, in order, and the baseline frames the
/// differences were taken against.
pub fn measure(
    rig: &mut Rig,
    probes: &[(&Candidate, usize)],
) -> Result<(Vec<Measure>, Frames), ScoreError> {
    let mut probing = Probing::new(probes);
    while !probing.step(rig)? {}
    Ok(probing.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::candidate::{Group, Kind, ValueType};

    fn candidate(value_type: ValueType, default: &[f32], min: f32, max: f32) -> Candidate {
        Candidate {
            id: 0,
            kind: Kind::Scale,
            group: Group::Shape,
            value_type,
            default: default.to_vec(),
            min: vec![min],
            max: vec![max],
            name: "x".to_string(),
            role: None,
            context: String::new(),
            sites: Vec::new(),
        }
    }

    #[test]
    fn floats_are_nudged_to_half_and_one_and_a_half() {
        let got = nudges(&candidate(ValueType::Float, &[4.0], 0.0, 8.0));
        assert_eq!(got, vec![vec![2.0], vec![6.0]], "half and one and a half");
    }

    #[test]
    fn a_nudge_never_leaves_the_range_or_repeats_the_default() {
        let got = nudges(&candidate(ValueType::Int, &[4.0], 1.0, 8.0));
        assert_eq!(got, vec![vec![2.0], vec![6.0]], "rounded integers");
        let narrow = nudges(&candidate(ValueType::Int, &[1.0], 1.0, 2.0));
        assert_eq!(
            narrow,
            vec![vec![2.0]],
            "half of 1 is the default again, so it is dropped"
        );
    }

    #[test]
    fn a_colour_goes_darker_and_lighter() {
        let got = nudges(&candidate(ValueType::Colour, &[0.2, 0.4, 0.8], 0.0, 1.0));
        let expected = [[0.1, 0.2, 0.4], [0.6, 0.7, 0.9]];
        for (probe, wanted) in got.iter().zip(expected) {
            for (value, want) in probe.iter().zip(wanted) {
                assert!(
                    (value - want).abs() < 1e-6,
                    "half brightness, then halfway to white: {got:?}"
                );
            }
        }
        assert_eq!(got.len(), 2, "two probes");
    }

    #[test]
    fn difference_is_a_mean_per_channel_and_ignores_alpha() {
        let a: Frames = vec![vec![0, 0, 0, 255, 255, 255, 255, 255]];
        let b: Frames = vec![vec![255, 0, 0, 0, 255, 255, 255, 0]];
        // One pixel differs by 255 in one of three channels; the other is
        // identical in rgb. 255 / (6 * 255).
        let got = difference(&a, &b);
        assert!((got - 1.0 / 6.0).abs() < 1e-6, "got {got}");
        assert_eq!(difference(&a, &a), 0.0, "identical frames");
    }

    #[test]
    fn spread_is_the_widest_pair_and_zero_for_one_render() -> anyhow::Result<()> {
        let frame = |value: u8| vec![vec![value, value, value, 255]];
        assert_eq!(
            spread(&[frame(9)]),
            0.0,
            "one render has nothing to differ from"
        );
        assert_eq!(spread(&[frame(9), frame(9)]), 0.0, "identical renders");
        let wide = spread(&[frame(0), frame(51), frame(102)]);
        assert!(
            (wide - 0.4).abs() < 1e-6,
            "the 0 and 102 pair is the widest: {wide}"
        );
        Ok(())
    }

    #[test]
    fn the_render_the_others_resemble_comes_first_and_a_stray_last() -> anyhow::Result<()> {
        let frame = |value: u8| vec![vec![value, value, value, 255]];
        let renders = [frame(10), frame(200), frame(12), frame(11), frame(13)];
        let order = nearest_first(&renders);
        assert_eq!(order.first(), Some(&2), "12 is the middle of the rest");
        assert_eq!(order.last(), Some(&1), "200 is the stray");
        assert_eq!(nearest_first(&[]), Vec::<usize>::new(), "nothing to order");
        Ok(())
    }

    #[test]
    fn black_means_every_colour_channel_is_zero() {
        assert!(is_black(&vec![vec![0, 0, 0, 255]]), "opaque black");
        assert!(!is_black(&vec![vec![0, 1, 0, 255]]), "a lit pixel");
    }
}

// ============================================================================
// Module:       strobe_app::show::moves::tests
// Description:  Recording and replaying control moves on two control banks,
//               with no scene and no GL: a hand, a script and a reaction.
//
// Dependencies: crate::show::moves, crate::session, strobe-scene,
//               strobe-playlist
// ============================================================================

//! [`Desk`] runs the frame the show runs, in the same order.

use super::*;
use anyhow::{Result, anyhow};
use strobe_playlist::{Move, MovesEnd};
use strobe_scene::control::Reaction;
use strobe_scene::control::kind::{Bang, Mode};
use strobe_scene::control::react::{Axes, Rate, Shape as Wave, Signals, Source};

const DT: f64 = 1.0 / 60.0;
/// Beats a second, at 120 BPM.
const PACE: f64 = 2.0;

fn def(name: &str, kind: ControlKind, max: f32) -> ControlDef {
    ControlDef {
        name: name.to_string(),
        kind,
        min: [0.0; MAX_DIMENSIONS],
        max: [max; MAX_DIMENSIONS],
        default: [0.0; MAX_DIMENSIONS],
        params: 1.0,
        group: None,
        description: None,
        labels: Vec::new(),
        values: Vec::new(),
    }
}

struct Desk {
    moves: Moves,
    scene: ControlBank,
    output: ControlBank,
    seconds: f64,
    /// The `flash` presses each frame's tick was given, in all.
    flashes: u32,
}

impl Desk {
    /// A scene with a slider, a toggle and a button, and an output with a
    /// brightness and a master.
    fn new() -> Result<Self> {
        let scene = ControlBank::new(vec![
            def("zoom", ControlKind::Slider(Mode::Plain), 2.0),
            def("invert", ControlKind::Toggle { smooth: false }, 1.0),
            def("flash", ControlKind::Bang(Bang::Plain), 1.0),
        ])?;
        let mut output = ControlBank::new(vec![
            def("brightness", ControlKind::Slider(Mode::Plain), 1.0),
            def("master", ControlKind::Slider(Mode::Plain), 1.0),
        ])?;
        output.keep_still("master");
        let mut desk = Self {
            moves: Moves::default(),
            scene,
            output,
            seconds: 0.0,
            flashes: 0,
        };
        desk.begin(None, 0.0);
        Ok(desk)
    }

    fn at(&self) -> Position {
        Position {
            seconds: self.seconds,
            beats: self.seconds * PACE,
        }
    }

    fn begin(&mut self, moves: Option<&CueMoves>, seconds: f64) {
        self.seconds = seconds;
        let at = self.at();
        self.moves.begin([&self.scene, &self.output], moves, at);
    }

    /// One frame, in which the scene's script does `script`.
    fn frame_with(&mut self, script: impl FnOnce(&mut ControlBank)) {
        let at = self.at();
        self.moves.observe([&self.scene, &self.output], at);
        self.seconds += DT;
        let at = self.at();
        self.moves.play([&mut self.scene, &mut self.output], at);
        script(&mut self.scene);
        self.flashes += self.scene.presses(2);
        self.scene.tick(DT as f32);
        self.output.tick(DT as f32);
        self.moves.settle([&self.scene, &self.output]);
    }

    fn frames(&mut self, seconds: f64) {
        for _ in 0..(seconds / DT).round() as usize {
            self.frame_with(|_| {});
        }
    }

    fn zoom(&self) -> f32 {
        self.scene.target(0).map_or(f32::NAN, |value| value[0])
    }

    fn brightness(&self) -> f32 {
        self.output.target(0).map_or(f32::NAN, |value| value[0])
    }

    /// Sweeps `zoom` from where it is to `to`, a step a frame.
    fn sweep(&mut self, to: f32, seconds: f64) {
        let from = self.zoom();
        let steps = (seconds / DT).round() as usize;
        for step in 1..=steps {
            let along = step as f32 / steps as f32;
            self.scene.set(0, None, &[from + (to - from) * along]);
            self.frame_with(|_| {});
        }
    }

    fn finish(&mut self) -> Result<CueMoves> {
        self.moves
            .finish()
            .map(|made| made.moves)
            .ok_or_else(|| anyhow!("nothing was being recorded"))
    }
}

fn near(a: f32, b: f32, within: f32) -> bool {
    (a - b).abs() <= within
}

fn lane(values: usize, points: &[(f64, f32)]) -> Lane {
    Lane {
        values,
        points: points
            .iter()
            .map(|(at, value)| Move {
                at: *at,
                value: [*value, 0.0, 0.0],
            })
            .collect(),
    }
}

fn zoomed(points: &[(f64, f32)]) -> CueMoves {
    CueMoves {
        length: points.last().map_or(0.0, |point| point.0),
        controls: [("zoom".to_string(), lane(1, points))].into(),
        ..CueMoves::default()
    }
}

#[test]
fn a_sweep_a_pause_and_a_jump_are_recorded_in_a_few_points_and_replayed() -> Result<()> {
    let mut desk = Desk::new()?;
    desk.moves.record(0, 0, false);
    desk.frames(1.0);
    desk.sweep(1.0, 2.0);
    desk.frames(2.0);
    desk.scene.set(0, None, &[0.25]);
    desk.frames(1.0);
    let moves = desk.finish()?;
    let points = moves
        .controls
        .get("zoom")
        .map(|lane| lane.points.len())
        .ok_or_else(|| anyhow!("no lane: {moves:?}"))?;
    assert!((4..=6).contains(&points), "{points} points: {moves:?}");
    assert_eq!(moves.lanes(), 1, "nothing else moved");
    assert_eq!(moves.base, TimeBase::Seconds, "no beat to count");

    let mut again = Desk::new()?;
    again.begin(Some(&moves), 0.0);
    let mut heard = |seconds: f64, wanted: f32, what: &str| {
        again.frames(seconds);
        assert!(
            near(again.zoom(), wanted, 0.03),
            "{what}: {} for {wanted}",
            again.zoom()
        );
    };
    heard(0.9, 0.0, "the cue's own before the first move");
    heard(1.1, 0.5, "half way up the sweep");
    heard(1.5, 1.0, "at the top");
    heard(1.4, 1.0, "still there at the end of the pause");
    heard(0.3, 0.25, "after the jump");
    heard(9.0, 0.25, "and it stays there when the recording is over");
    Ok(())
}

#[test]
fn a_recording_counts_beats_when_the_cue_does_and_keeps_an_older_lanes_base() -> Result<()> {
    let mut desk = Desk::new()?;
    desk.moves.record(0, 0, true);
    desk.frames(1.0);
    desk.scene.set(0, None, &[1.0]);
    desk.frames(2.0);
    let moves = desk.finish()?;
    assert_eq!(moves.base, TimeBase::Beats, "the music's");
    let at = moves
        .controls
        .get("zoom")
        .and_then(|lane| lane.points.first())
        .map_or(f64::NAN, |point| point.at);
    assert!((at - 2.0).abs() < 0.05, "a second in is beat {at}");
    assert!((moves.length - 8.0).abs() < 1e-9, "whole bars, for a loop");

    desk.begin(Some(&zoomed(&[(1.0, 0.5)])), 0.0);
    desk.moves.record(0, 0, true);
    desk.scene.press(1);
    desk.frames(0.5);
    let base = desk.finish()?.base;
    assert_eq!(base, TimeBase::Seconds, "as the lane already there");
    Ok(())
}

#[test]
fn only_the_operator_is_recorded_not_the_script_the_replay_or_the_master() -> Result<()> {
    let mut desk = Desk::new()?;
    desk.begin(Some(&zoomed(&[(0.0, 0.0), (1.0, 1.0)])), 0.0);
    desk.moves.record(0, 0, false);
    for frame in 0..60 {
        if frame == 30 {
            desk.scene.press(2);
            desk.output.set(1, None, &[0.5]);
        }
        desk.frame_with(|bank| bank.set(1, None, &[(frame % 2) as f32]));
    }
    let moves = desk.finish()?;
    assert_eq!(moves.output.len(), 0, "the master is the fader's alone");
    let names: Vec<&String> = moves.controls.keys().collect();
    assert_eq!(names, ["flash"], "the button the operator pressed");
    assert_eq!(moves.controls["flash"].points.len(), 1, "once");
    assert!(near(desk.zoom(), 1.0, 0.02), "the other lane played on");
    Ok(())
}

#[test]
fn a_control_the_operator_moves_is_theirs_until_the_cue_starts_again() -> Result<()> {
    let mut desk = Desk::new()?;
    let mut moves = zoomed(&[(0.0, 0.0), (4.0, 2.0)]);
    moves
        .output
        .insert("brightness".into(), lane(1, &[(0.0, 0.0), (4.0, 1.0)]));
    desk.begin(Some(&moves), 0.0);
    desk.frames(1.0);
    assert!(near(desk.zoom(), 0.5, 0.02), "replaying");
    desk.scene.set(0, None, &[1.75]);
    desk.frames(1.0);
    assert!(near(desk.zoom(), 1.75, 1e-6), "taken over: {}", desk.zoom());
    assert!(
        near(desk.brightness(), 0.5, 0.02),
        "the other lane plays on"
    );
    assert!(desk.moves.is_taken(Bank::Scene, "zoom"), "and it says so");
    assert!(
        !desk.moves.is_taken(Bank::Output, "brightness"),
        "of one only"
    );
    desk.scene.set(0, None, &[0.0]);
    desk.begin(Some(&moves), 0.0);
    desk.frames(1.0);
    assert!(near(desk.zoom(), 0.5, 0.02), "the next start replays it");
    Ok(())
}

#[test]
fn a_reaction_pushes_round_the_replayed_value_and_is_never_recorded() -> Result<()> {
    let mut desk = Desk::new()?;
    desk.scene.set_reaction(
        0,
        Reaction {
            source: Source::Lfo {
                shape: Wave::Sine,
                rate: Rate::Hz(2.0),
                both: false,
            },
            attack: 0.0,
            release: 0.0,
            amount: 0.25,
            axes: Axes::Both,
            step: None,
        },
    );
    desk.begin(Some(&zoomed(&[(0.0, 0.5), (2.0, 1.0)])), 0.0);
    desk.moves.record(0, 0, false);
    let mut pushed: f32 = 0.0;
    for frame in 0..120 {
        let at = desk.at();
        desk.moves.observe([&desk.scene, &desk.output], at);
        desk.seconds += DT;
        let at = desk.at();
        desk.moves.play([&mut desk.scene, &mut desk.output], at);
        desk.scene.tick_with(DT as f32, 1.0, &Signals::SILENT);
        desk.moves.settle([&desk.scene, &desk.output]);
        let wanted = 0.5 + 0.25 * (frame + 1) as f32 * DT as f32;
        assert!(
            near(desk.zoom(), wanted, 0.01),
            "the target is the replay's"
        );
        let output = desk.scene.output(0).map_or(f32::NAN, |value| value[0]);
        assert!(output >= desk.zoom() - 0.01, "pushed from there");
        pushed = pushed.max(output - desk.zoom());
    }
    assert!(pushed > 0.3, "by the reaction's amount: {pushed}");
    assert!(desk.finish()?.is_empty(), "nobody moved anything");
    Ok(())
}

#[test]
fn a_loop_starts_over_from_the_cues_own_value_and_presses_again() -> Result<()> {
    let mut desk = Desk::new()?;
    desk.scene.set(0, None, &[1.5]);
    let mut moves = zoomed(&[(0.5, 0.0), (1.0, 1.0)]);
    moves.length = 1.0;
    moves.end = MovesEnd::Loop;
    moves
        .controls
        .insert("flash".into(), lane(0, &[(0.25, 0.0)]));
    desk.begin(Some(&moves), 0.0);
    desk.frames(0.9);
    assert!(near(desk.zoom(), 0.8, 0.05), "first time round");
    desk.frames(0.3);
    assert!(
        near(desk.zoom(), 1.5, 1e-6),
        "its own again: {}",
        desk.zoom()
    );
    desk.frames(0.7);
    assert!(near(desk.zoom(), 0.8, 0.05), "second time round");
    assert_eq!(desk.flashes, 2, "a press each time");
    Ok(())
}

#[test]
fn a_cue_resumed_part_way_is_where_the_recording_is_and_presses_nothing_old() -> Result<()> {
    let mut moves = zoomed(&[(0.0, 0.0), (10.0, 2.0)]);
    moves.controls.insert(
        "flash".into(),
        lane(0, &[(1.0, 0.0), (2.0, 0.0), (6.0, 0.0)]),
    );
    moves
        .controls
        .insert("invert".into(), lane(1, &[(1.0, 1.0)]));
    let mut before = Desk::new()?;
    before.output.set(0, None, &[0.75]);
    before.begin(Some(&moves), 0.0);
    before.frames(4.0);
    before.scene.set(0, None, &[0.125]);
    before.frames(1.0);
    let mut targets = Targets {
        scene: vec![(0, [before.zoom(), 0.0, 0.0]), (1, [1.0, 0.0, 0.0])],
        meta: vec![(0, [before.brightness(), 0.0, 0.0])],
        ..Targets::default()
    };
    before.moves.operators(&mut targets);
    assert_eq!(targets.taken, [0], "zoom is the operator's");
    assert!(near(targets.scene[1].1[0], 0.0, 1e-6), "the toggle is not");

    let mut after = Desk::new()?;
    after.begin(Some(&moves), 5.0);
    after.frame_with(|_| {});
    assert!(near(after.zoom(), 1.0, 0.02), "in place on the first frame");
    // As `Session::restore_control_targets` does it.
    for (index, value) in &targets.scene {
        after.scene.set(*index, None, value);
    }
    for (index, value) in &targets.meta {
        after.output.set(*index, None, value);
    }
    after
        .moves
        .restored([&after.scene, &after.output], &targets);
    after.frames(0.5);
    assert!(near(after.zoom(), 0.125, 1e-6), "still the operator's");
    assert!(near(after.brightness(), 0.75, 1e-6), "and so is this");
    let inverted = after.scene.target(1).map(|value| value[0]);
    assert_eq!(inverted, Some(1.0), "the toggle's lane goes on");
    assert_eq!(after.flashes, 0, "old presses are over");
    after.frames(1.0);
    assert_eq!(after.flashes, 1, "the one to come does come");
    Ok(())
}

#[test]
fn the_next_cue_gets_the_output_as_the_operator_had_it() -> Result<()> {
    let mut desk = Desk::new()?;
    desk.output.set(0, None, &[0.75]);
    let moves = CueMoves {
        output: [("brightness".to_string(), lane(1, &[(0.0, 0.1)]))].into(),
        ..CueMoves::default()
    };
    desk.begin(Some(&moves), 0.0);
    assert!(
        desk.moves.given_back(&desk.output).is_none(),
        "untouched yet"
    );
    desk.frames(1.0);
    assert!(near(desk.brightness(), 0.1, 1e-3), "replayed");
    let back = desk
        .moves
        .given_back(&desk.output)
        .ok_or_else(|| anyhow!("nothing to give back"))?;
    let value = back.target(0).map_or(f32::NAN, |value| value[0]);
    assert!(near(value, 0.75, 1e-6), "as it was: {value}");
    desk.output.set(0, None, &[0.3]);
    desk.frames(0.1);
    assert!(
        desk.moves.given_back(&desk.output).is_none(),
        "the operator's own change is not undone"
    );
    Ok(())
}

#[test]
fn a_lane_cleared_while_it_plays_lets_go_and_other_lanes_go_on() -> Result<()> {
    let mut desk = Desk::new()?;
    desk.scene.set(0, None, &[1.5]);
    let mut moves = zoomed(&[(0.0, 0.0), (4.0, 1.0)]);
    moves
        .output
        .insert("brightness".into(), lane(1, &[(0.0, 0.0), (4.0, 1.0)]));
    desk.begin(Some(&moves), 0.0);
    desk.frames(1.0);
    moves.controls.clear();
    let at = desk.at();
    desk.moves
        .carry_on([&desk.scene, &desk.output], Some(&moves), at);
    desk.frames(1.0);
    assert!(
        near(desk.zoom(), 1.5, 1e-6),
        "the cue's own: {}",
        desk.zoom()
    );
    assert!(
        !desk.moves.is_taken(Bank::Scene, "zoom"),
        "by nobody's hand"
    );
    assert!(near(desk.brightness(), 0.5, 0.02), "still replaying");
    Ok(())
}

#[test]
fn a_scene_loaded_again_mid_cue_keeps_its_lanes_and_whose_they_are() -> Result<()> {
    let mut desk = Desk::new()?;
    let mut moves = zoomed(&[(0.0, 0.0), (4.0, 2.0)]);
    moves
        .controls
        .insert("invert".into(), lane(1, &[(0.0, 1.0)]));
    desk.begin(Some(&moves), 0.0);
    desk.frames(1.0);
    desk.scene.press(1);
    desk.frames(0.1);
    // The same scene with a control added in front.
    desk.scene = ControlBank::new(vec![
        def("new", ControlKind::Slider(Mode::Plain), 1.0),
        def("zoom", ControlKind::Slider(Mode::Plain), 2.0),
        def("flash", ControlKind::Bang(Bang::Plain), 1.0),
        def("invert", ControlKind::Toggle { smooth: false }, 1.0),
    ])?;
    desk.frames(0.9);
    let value = |index| desk.scene.target(index).map_or(f32::NAN, |value| value[0]);
    assert!(
        near(value(1), 1.0, 0.02),
        "zoom is found by name: {}",
        value(1)
    );
    assert!(near(value(0), 0.0, 1e-6), "and nothing is in its old place");
    assert!(near(value(3), 0.0, 1e-6), "invert is still the operator's");
    Ok(())
}

#[test]
fn a_replayed_frame_allocates_nothing() -> Result<()> {
    let mut desk = Desk::new()?;
    let mut moves = zoomed(&[(0.0, 0.0), (0.5, 2.0), (1.0, 0.0)]);
    moves.length = 1.0;
    moves.end = MovesEnd::Loop;
    moves
        .controls
        .insert("flash".into(), lane(0, &[(0.25, 0.0)]));
    moves
        .output
        .insert("brightness".into(), lane(1, &[(0.0, 0.0), (1.0, 1.0)]));
    desk.begin(Some(&moves), 0.0);
    desk.frames(0.1);
    let counted = allocation_counter::measure(|| desk.frames(3.0));
    assert_eq!(counted.count_total, 0, "three times round the loop");
    assert_eq!(desk.flashes, 3, "and it did play");
    Ok(())
}

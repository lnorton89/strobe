// ============================================================================
// Module:       reactions (integration test)
// Description:  Reactions as a host uses them: the base value kept, the same
//               curve at any frame rate, every kind of control, presets.
//
// Dependencies: strobe-scene, anyhow, serde_json
// ============================================================================

//! What D1219 to D1224 promise, checked through the public API.

use anyhow::{Result, anyhow};
use strobe_scene::control::react::{
    Axes, Band, Event, FASTEST, Follow, Rate, Reaction, Shape, Signals, Source, Steps, period,
};
use strobe_scene::control::{ControlBank, ControlDef};
use strobe_scene::json::RawControl;
use strobe_scene::preset::{Channels, Preset};

const BPM: f32 = 120.0;

/// One control of every kind.
const EVERY_KIND: [&str; 16] = [
    r#"{ "NAME": "plain", "TYPE": "slider", "MIN": 0, "MAX": 2, "DEFAULT": 0.6 }"#,
    r#"{ "NAME": "eased", "TYPE": "slider smooth", "PARAMS": 0.05, "DEFAULT": 0.3 }"#,
    r#"{ "NAME": "knob", "TYPE": "knob", "MIN": 4, "MAX": -4, "DEFAULT": 1 }"#,
    r#"{ "NAME": "speed", "TYPE": "slider speed", "MIN": -2, "MAX": 2, "DEFAULT": 0.5 }"#,
    r#"{ "NAME": "travel", "TYPE": "knob traveler", "MIN": 0, "MAX": 2, "DEFAULT": 0.5 }"#,
    r#"{ "NAME": "pad", "TYPE": "xy", "MIN": [0, 0], "MAX": [1, 1], "DEFAULT": [0.2, 0.7] }"#,
    r#"{ "NAME": "pad_smooth", "TYPE": "xy smooth", "DEFAULT": [0.2, 0.3] }"#,
    r#"{ "NAME": "on_off", "TYPE": "toggle", "DEFAULT": 0 }"#,
    r#"{ "NAME": "on_off_smooth", "TYPE": "toggle smooth", "PARAMS": 0.1, "DEFAULT": 1 }"#,
    r#"{ "NAME": "tint", "TYPE": "color", "DEFAULT": [0.8, 0.4, 0.2] }"#,
    r#"{ "NAME": "tint_smooth", "TYPE": "color smooth", "DEFAULT": [0.1, 0.1, 0.5] }"#,
    r#"{ "NAME": "mode", "TYPE": "dropdown", "LABELS": ["a", "b", "c"], "VALUES": [3, 5, 9] }"#,
    r#"{ "NAME": "mode_smooth", "TYPE": "dropdown smooth", "PARAMS": 0.2, "VALUES": [0, 1, 2], "LABELS": ["a", "b", "c"] }"#,
    r#"{ "NAME": "hit", "TYPE": "bang" }"#,
    r#"{ "NAME": "hit_smooth", "TYPE": "bang smooth", "PARAMS": 0.2 }"#,
    r#"{ "NAME": "count", "TYPE": "bang counter" }"#,
];

fn bank(controls: &[&str]) -> Result<ControlBank> {
    let mut defs = Vec::new();
    for json in controls {
        let raw: RawControl = serde_json::from_str(json)?;
        defs.push(ControlDef::from_raw(&raw)?);
    }
    Ok(ControlBank::new(defs)?)
}

fn index(bank: &ControlBank, name: &str) -> Result<usize> {
    bank.find(name).ok_or_else(|| anyhow!("no `{name}`"))
}

fn out(bank: &ControlBank, index: usize) -> f32 {
    bank.output(index).map_or(f32::NAN, |values| values[0])
}

/// The music at `time`: a steady grid, and a bass that swells to 0.8 on
/// every beat and is gone between two.
fn music(time: f64) -> Signals {
    let beats = time * f64::from(BPM) / 60.0;
    let bass = (0.4 + 0.4 * (std::f64::consts::TAU * beats).cos()) as f32;
    Signals {
        hits: [bass; Band::COUNT],
        levels: [bass; Band::COUNT],
        bpm: BPM,
        beats,
        ..Signals::SILENT
    }
}

/// Ticks `bank` through `frames` frames of `rate` a second, reading `read`
/// after each.
fn run(bank: &mut ControlBank, rate: u32, frames: u32, mut read: impl FnMut(u32, &ControlBank)) {
    for frame in 1..=frames {
        let time = f64::from(frame) / f64::from(rate);
        bank.tick_with(1.0 / rate as f32, 1.0, &music(time));
        read(frame, bank);
    }
}

fn beat() -> Source {
    Source::Event { event: Event::Beat }
}

fn bass() -> Source {
    Source::Band {
        band: Band::Bass,
        follow: Follow::Hits,
    }
}

fn lfo(shape: Shape, rate: Rate) -> Source {
    Source::Lfo {
        shape,
        rate,
        both: false,
    }
}

fn reaction(source: Source, attack: f32, release: f32, amount: f32) -> Reaction {
    Reaction {
        source,
        attack,
        release,
        amount,
        axes: Axes::Both,
        step: None,
    }
}

#[test]
fn two_frame_rates_draw_one_curve() -> Result<()> {
    let sources = [
        ("beat", beat()),
        ("bass", bass()),
        ("free LFO", lfo(Shape::Sine, Rate::Hz(0.7))),
        ("bar LFO", lfo(Shape::Triangle, Rate::Beats(4.0))),
        ("random LFO", lfo(Shape::Drift, Rate::Beats(2.0))),
    ];
    for (what, source) in sources {
        let mut curves: Vec<Vec<f32>> = Vec::new();
        for rate in [30_u32, 60, 240] {
            let mut bank = bank(&EVERY_KIND)?;
            let (attack, release) = match source {
                Source::Lfo { .. } => source.times(),
                Source::Band { .. } | Source::Event { .. } => (0.1, 0.4),
            };
            bank.set_reaction(0, reaction(source, attack, release, 0.5));
            let mut curve = Vec::new();
            // Read at the thirtieths of a second all three share.
            run(&mut bank, rate, rate * 4, |frame, bank| {
                if frame % (rate / 30) == 0 {
                    curve.push(out(bank, 0));
                }
            });
            curves.push(curve);
        }
        let Some((first, rest)) = curves.split_first() else {
            return Err(anyhow!("no curves"));
        };
        let spread = first.iter().copied().fold(0.0_f32, f32::max)
            - first.iter().copied().fold(9.0_f32, f32::min);
        assert!(spread > 0.3, "{what} moves the control: {spread}");
        for other in rest {
            for (at, (a, b)) in first.iter().zip(other).enumerate() {
                // A level that moves is heard once a frame, so a coarse
                // frame is up to one behind; the rest is exact.
                let near = if what == "bass" { 0.08 } else { 1.0e-3 };
                assert!(
                    (a - b).abs() < near,
                    "{what} at {at}/30 s: {a} at 30 fps, {b} faster"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn a_reaction_never_writes_the_target_and_leaves_the_exact_base() -> Result<()> {
    for source in [bass(), beat(), lfo(Shape::Square, Rate::Hz(2.0))] {
        let mut moved = bank(&EVERY_KIND)?;
        let mut still = bank(&EVERY_KIND)?;
        for i in 0..moved.defs().len() {
            let def = moved.shared_defs();
            let Some(def) = def.get(i) else { continue };
            moved.set_reaction(i, Reaction::new(source, def, &def.default));
        }
        let mut differed = vec![false; moved.defs().len()];
        for frame in 1..=240 {
            let now = music(f64::from(frame) / 60.0);
            moved.tick_with(1.0 / 60.0, 1.0, &now);
            still.tick_with(1.0 / 60.0, 1.0, &now);
            for (i, differed) in differed.iter_mut().enumerate() {
                assert_eq!(
                    moved.target(i),
                    still.target(i),
                    "the target is not written"
                );
                *differed |= moved.output(i) != still.output(i);
            }
        }
        for (def, differed) in moved.defs().iter().zip(&differed) {
            assert!(*differed, "{source:?} moves `{}`", def.name);
        }
        for i in 0..moved.defs().len() {
            moved.clear_reaction(i);
        }
        assert!(!moved.reacts(), "nothing is left behind");
        for i in 0..moved.defs().len() {
            let kind = moved.defs().get(i).map(|def| def.kind.type_text());
            // What adds up keeps what it added, and a smooth dropdown and a
            // smooth bang ease home as the scene has them ease.
            let kept = matches!(
                kind,
                Some(
                    "slider speed"
                        | "knob traveler"
                        | "bang"
                        | "bang smooth"
                        | "bang counter"
                        | "dropdown"
                        | "dropdown smooth"
                )
            );
            if !kept {
                assert_eq!(
                    moved.output(i),
                    still.output(i),
                    "{kind:?}: exactly its own at once"
                );
            }
        }
        for _ in 0..600 {
            moved.tick(1.0 / 60.0);
            still.tick(1.0 / 60.0);
        }
        for name in ["mode", "mode_smooth", "hit", "hit_smooth"] {
            let i = index(&moved, name)?;
            assert!(
                (out(&moved, i) - out(&still, i)).abs() < 1.0e-3,
                "{name} settles on its own value"
            );
        }
    }
    Ok(())
}

#[test]
fn a_bank_with_no_reactions_ticks_as_it_always_did() -> Result<()> {
    let mut plain = bank(&EVERY_KIND)?;
    let mut heard = bank(&EVERY_KIND)?;
    for frame in 1..=120 {
        plain.tick(1.0 / 60.0);
        heard.tick_with(1.0 / 60.0, 1.0, &music(f64::from(frame) / 60.0));
        for i in 0..plain.defs().len() {
            assert_eq!(
                plain.output(i),
                heard.output(i),
                "control {i}, frame {frame}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_fast_attack_is_not_swallowed_by_a_slow_control() -> Result<()> {
    // PARAMS 0.01 takes well over a second to settle; the hit is there on
    // its own frame.
    let mut slow = bank(&[r#"{ "NAME": "s", "TYPE": "slider smooth", "PARAMS": 0.01 }"#])?;
    slow.set_reaction(0, reaction(beat(), 0.0, 0.3, 0.5));
    let mut peak = 0.0_f32;
    run(&mut slow, 60, 60, |_, bank| peak = peak.max(out(bank, 0)));
    assert!(peak > 0.49, "the push arrives whole: {peak}");
    // And the control's own smoothing is the scene's, push or no push.
    let mut twin = bank(&[r#"{ "NAME": "s", "TYPE": "slider smooth", "PARAMS": 0.01 }"#])?;
    slow.set(0, None, &[0.4]);
    twin.set(0, None, &[0.4]);
    for frame in 61..=90 {
        slow.tick_with(1.0 / 60.0, 1.0, &music(f64::from(frame) / 60.0));
        twin.tick(1.0 / 60.0);
    }
    slow.clear_reaction(0);
    for _ in 0..30 {
        twin.tick(0.0);
    }
    let gap = out(&slow, 0) - out(&twin, 0);
    assert!(gap.abs() < 0.2, "the base eased as its twin did: {gap}");
    Ok(())
}

#[test]
fn the_push_stops_at_the_ends_of_the_range_either_way_round() -> Result<()> {
    let mut bank = bank(&EVERY_KIND)?;
    let (plain, knob) = (index(&bank, "plain")?, index(&bank, "knob")?);
    bank.set(plain, None, &[1.8]);
    bank.set(knob, None, &[-3.5]);
    for i in [plain, knob] {
        bank.set_reaction(i, reaction(beat(), 0.0, 1.0, 1.0));
    }
    let (mut high, mut low) = (0.0_f32, 0.0_f32);
    run(&mut bank, 60, 60, |_, bank| {
        high = high.max(out(bank, plain));
        low = low.min(out(bank, knob));
    });
    assert_eq!(high, 2.0, "the top of a 0..2 slider");
    assert_eq!(
        low, -4.0,
        "an inverted knob goes toward its MAX, which is -4"
    );
    bank.set_reaction(plain, reaction(beat(), 0.0, 1.0, -1.0));
    let mut down = 2.0_f32;
    run(&mut bank, 60, 60, |_, bank| {
        down = down.min(out(bank, plain))
    });
    assert_eq!(
        down, 0.0,
        "below zero it goes down, and stops at the bottom"
    );
    Ok(())
}

#[test]
fn the_first_reaction_goes_where_there_is_room() -> Result<()> {
    let bank = bank(&EVERY_KIND)?;
    let amount = |name: &str, target: f32| -> Result<f32> {
        let i = index(&bank, name)?;
        let def = bank.defs().get(i).ok_or_else(|| anyhow!("no def"))?;
        Ok(Reaction::new(beat(), def, &[target; 3]).amount)
    };
    assert_eq!(amount("plain", 0.6)?, 0.5, "low in its range: up");
    assert_eq!(amount("plain", 1.9)?, -0.5, "near the top: down");
    assert_eq!(amount("on_off", 0.0)?, 1.0, "off: switched on");
    assert_eq!(amount("on_off", 1.0)?, -1.0, "on: switched off");
    assert_eq!(
        amount("mode", 2.0)?,
        -1.0,
        "the last option: back through them"
    );
    Ok(())
}

#[test]
fn a_moved_slider_keeps_reacting_round_its_new_place() -> Result<()> {
    let mut bank = bank(&EVERY_KIND)?;
    bank.set_reaction(
        0,
        reaction(lfo(Shape::Square, Rate::Beats(4.0)), 0.0, 0.0, 0.25),
    );
    // As a MIDI knob writes it, normalised; pickup reads the target back.
    bank.set_normalized(0, None, &[0.5]);
    bank.tick_with(1.0 / 60.0, 1.0, &music(0.1));
    assert_eq!(
        bank.target(0).map(|t| t[0]),
        Some(1.0),
        "the knob's own place"
    );
    assert_eq!(out(&bank, 0), 1.5, "a quarter of 0..2 above it");
    assert_eq!(bank.live(0).map(|v| v[0]), Some(1.5), "and the row is told");
    Ok(())
}

#[test]
fn a_speed_control_is_pushed_in_its_rate_and_keeps_its_distance() -> Result<()> {
    let mut bank = bank(&EVERY_KIND)?;
    let speed = index(&bank, "speed")?;
    bank.set_reaction(
        speed,
        reaction(lfo(Shape::Square, Rate::Beats(4.0)), 0.0, 0.0, 0.25),
    );
    // Up for the first half of a two-second bar: 0.5 + 1 a second.
    run(&mut bank, 60, 59, |_, _| {});
    let up = out(&bank, speed);
    assert!((up - 1.475).abs() < 0.03, "a second at 1.5 a second: {up}");
    assert_eq!(
        bank.live(speed).map(|v| v[0]),
        Some(1.5),
        "the row shows the rate"
    );
    bank.clear_reaction(speed);
    assert_eq!(out(&bank, speed), up, "it does not jump back");
    bank.tick(1.0);
    assert!(
        (out(&bank, speed) - up - 0.5).abs() < 1.0e-4,
        "its own rate again"
    );
    Ok(())
}

#[test]
fn one_direction_of_a_pad_can_react_alone() -> Result<()> {
    let mut bank = bank(&EVERY_KIND)?;
    let pad = index(&bank, "pad")?;
    let mut only_y = reaction(beat(), 0.0, 1.0, 0.2);
    only_y.axes = Axes::Y;
    bank.set_reaction(pad, only_y);
    bank.tick_with(0.01, 1.0, &music(0.49));
    bank.tick_with(0.01, 1.0, &music(0.5));
    let at = bank.output(pad).copied().unwrap_or_default();
    assert_eq!(at[0], 0.2, "left and right stay");
    assert!((at[1] - 0.9).abs() < 1.0e-5, "up it goes: {}", at[1]);
    Ok(())
}

#[test]
fn a_colour_goes_lighter_or_darker_and_keeps_its_hue() -> Result<()> {
    let mut bank = bank(&EVERY_KIND)?;
    let tint = index(&bank, "tint")?;
    let hold = lfo(Shape::Square, Rate::Beats(4.0));
    bank.set_reaction(tint, reaction(hold, 0.0, 0.0, -0.5));
    bank.tick_with(0.01, 1.0, &music(0.1));
    let dark = bank.output(tint).copied().unwrap_or_default();
    for (got, want) in dark.iter().zip([0.4, 0.2, 0.1]) {
        assert!((got - want).abs() < 1.0e-6, "half as light: {dark:?}");
    }
    bank.set_reaction(tint, reaction(hold, 0.0, 0.0, 1.0));
    bank.tick_with(0.01, 1.0, &music(0.12));
    assert_eq!(
        bank.output(tint),
        Some(&[1.0, 1.0, 1.0]),
        "all the way is white"
    );
    Ok(())
}

/// How often `name` changed over ten seconds, at 60 frames a second.
fn changes(bank: &mut ControlBank, name: &str, bpm: f32) -> Result<u32> {
    let i = index(bank, name)?;
    let (mut count, mut was) = (0, out(bank, i));
    for frame in 1..=600 {
        let mut now = music(f64::from(frame) / 60.0);
        now.beats = f64::from(frame) / 3600.0 * f64::from(bpm);
        now.bpm = bpm;
        bank.tick_with(1.0 / 60.0, 1.0, &now);
        let is = out(bank, i);
        count += u32::from((is - was).abs() > 1.0e-6);
        was = is;
    }
    Ok(count)
}

#[test]
fn a_switch_flips_on_the_beat_and_no_faster_than_is_safe() -> Result<()> {
    let at = |bpm: f32| -> Result<u32> {
        let mut bank = bank(&EVERY_KIND)?;
        let i = index(&bank, "on_off")?;
        bank.set_reaction(i, reaction(beat(), 0.0, 0.2, 1.0));
        changes(&mut bank, "on_off", bpm)
    };
    // Each beat is one change up and one down.
    assert_eq!(
        at(120.0)?,
        39,
        "twenty beats in ten seconds, the last still up"
    );
    let fast = at(300.0)?;
    assert!(
        fast <= 62,
        "300 BPM is five a second; it is held to three: {fast}"
    );
    Ok(())
}

#[test]
fn a_dropdown_steps_through_its_options_no_faster_than_is_safe() -> Result<()> {
    let mut bank = bank(&EVERY_KIND)?;
    let mode = index(&bank, "mode")?;
    bank.set_reaction(
        mode,
        reaction(lfo(Shape::Triangle, Rate::Beats(8.0)), 0.0, 0.0, 1.0),
    );
    let mut seen = Vec::new();
    run(&mut bank, 60, 240, |_, bank| {
        let value = out(bank, mode);
        if seen.last() != Some(&value) {
            seen.push(value);
        }
    });
    assert_eq!(
        seen,
        [3.0, 5.0, 9.0, 5.0, 3.0],
        "up the list and back, by value"
    );
    bank.set_reaction(
        mode,
        reaction(lfo(Shape::Triangle, Rate::Hz(3.0)), 0.0, 0.0, 1.0),
    );
    let count = changes(&mut bank, "mode", BPM)?;
    assert!(
        count <= 31,
        "three changes a second at most: {count} in ten"
    );
    Ok(())
}

#[test]
fn a_bang_is_pressed_by_each_source() -> Result<()> {
    let presses = |source: Source, amount: f32| -> Result<f32> {
        let mut bank = bank(&EVERY_KIND)?;
        let count = index(&bank, "count")?;
        bank.set_reaction(count, reaction(source, 0.0, 0.0, amount));
        // 4.1 seconds: beats at 0.5, 1 ... 4, so eight of them.
        run(&mut bank, 60, 246, |_, _| {});
        Ok(out(&bank, count))
    };
    assert_eq!(presses(beat(), 0.5)?, 8.0, "every beat");
    assert_eq!(
        presses(
            Source::Event {
                event: Event::Downbeat
            },
            0.5
        )?,
        2.0,
        "every bar"
    );
    assert_eq!(
        presses(bass(), 0.5)?,
        9.0,
        "every bass hit, the first at once"
    );
    assert_eq!(
        presses(bass(), 0.1)?,
        0.0,
        "0.8 is not enough when asked for 0.9"
    );
    assert_eq!(
        presses(lfo(Shape::Sine, Rate::Beats(2.0)), 0.5)?,
        4.0,
        "every turn"
    );
    Ok(())
}

#[test]
fn a_reaction_on_the_window_follows_it_and_no_band() -> Result<()> {
    let window = |follow| Source::Band {
        band: Band::Window,
        follow,
    };
    let mut bank = bank(&EVERY_KIND)?;
    bank.set_reaction(0, reaction(window(Follow::Level), 0.0, 0.0, 0.5));
    let at_rest = 0.6;
    let mut now = Signals::SILENT;
    now.levels = [1.0; Band::COUNT];
    now.hits = [1.0; Band::COUNT];
    now.levels[Band::Window.index()] = 0.0;
    bank.tick_with(0.016, 1.0, &now);
    assert_eq!(out(&bank, 0), at_rest, "five loud bands are not the window");
    now.levels[Band::Window.index()] = 1.0;
    bank.tick_with(0.016, 1.0, &now);
    assert!(
        (out(&bank, 0) - (at_rest + 1.0)).abs() < 1.0e-6,
        "it follows how loud the window is: {}",
        out(&bank, 0)
    );
    bank.set_reaction(0, reaction(window(Follow::Hits), 0.0, 0.0, 0.5));
    now.hits[Band::Window.index()] = 0.0;
    bank.tick_with(0.016, 1.0, &now);
    assert_eq!(out(&bank, 0), at_rest, "or its hits, when asked for those");
    Ok(())
}

#[test]
fn a_preset_that_names_the_window_loads_anywhere() -> Result<()> {
    // Where the window lies is not in the file: this one loads whatever the
    // app's is, the default included (D1330).
    let text = r#"{ "scene": { "plain": 1.0 }, "reactions": {
        "plain": { "on": "band", "band": "window", "follow": "level", "amount": 0.5 } } }"#;
    let mut bank = bank(&EVERY_KIND)?;
    let mut meta = strobe_scene::meta::bank()?;
    let preset = Preset::from_text(text)?;
    let problems = preset.apply(&mut bank, &mut meta);
    assert!(problems.is_empty(), "it loads: {problems:?}");
    assert_eq!(
        bank.reaction(0).map(|r| r.source),
        Some(Source::Band {
            band: Band::Window,
            follow: Follow::Level
        }),
        "and reacts to the window"
    );
    assert!(
        preset.to_text()?.contains(r#""window""#),
        "and is written as it was read"
    );
    Ok(())
}

#[test]
fn events_answer_what_happens_after_the_reaction_is_made() -> Result<()> {
    let mut bank = bank(&EVERY_KIND)?;
    let drop = Source::Event { event: Event::Drop };
    bank.set_reaction(0, reaction(drop, 0.0, 2.0, 0.5));
    let mut now = Signals {
        drops: 7,
        ..Signals::SILENT
    };
    bank.tick_with(0.016, 1.0, &now);
    assert_eq!(out(&bank, 0), 0.6, "seven old drops are not news");
    now.drops = 8;
    bank.tick_with(0.016, 1.0, &now);
    assert!((out(&bank, 0) - 1.6).abs() < 1.0e-6, "the eighth is");
    for _ in 0..125 {
        bank.tick_with(0.016, 1.0, &now);
    }
    assert!(
        (out(&bank, 0) - 0.65).abs() < 0.001,
        "a release is 95 % of the way"
    );
    for _ in 0..375 {
        bank.tick_with(0.016, 1.0, &now);
    }
    assert_eq!(out(&bank, 0), 0.6, "and then it is over, exactly");
    bank.try_reaction(0);
    bank.tick_with(0.016, 1.0, &now);
    assert!((out(&bank, 0) - 1.6).abs() < 1.0e-6, "tried without a drop");
    Ok(())
}

#[test]
fn a_downbeat_follows_the_estimate_and_counts_from_zero_without_one() -> Result<()> {
    let first = |downbeat: f64| -> Result<u32> {
        let mut bank = bank(&EVERY_KIND)?;
        let count = index(&bank, "count")?;
        let source = Source::Event {
            event: Event::Downbeat,
        };
        bank.set_reaction(count, reaction(source, 0.0, 0.0, 0.5));
        for frame in 1..=600 {
            let mut now = music(f64::from(frame) / 60.0);
            now.downbeat = downbeat;
            bank.tick_with(1.0 / 60.0, 1.0, &now);
            if out(&bank, count) > 0.0 {
                return Ok(frame);
            }
        }
        Err(anyhow!("no bar in ten seconds"))
    };
    assert_eq!(first(0.0)?, 120, "no estimate: the grid's fourth beat");
    assert_eq!(
        first(3.0)?,
        90,
        "bars start on beat 3, half a second sooner"
    );
    Ok(())
}

#[test]
fn a_grid_that_steps_back_does_not_count_a_beat_twice() -> Result<()> {
    let mut bank = bank(&EVERY_KIND)?;
    let count = index(&bank, "count")?;
    bank.set_reaction(count, reaction(beat(), 0.0, 0.0, 0.5));
    for beats in [7.5, 8.02, 7.96, 8.01, 8.5] {
        let now = Signals {
            beats,
            ..Signals::SILENT
        };
        bank.tick_with(0.5, 1.0, &now);
    }
    assert_eq!(out(&bank, count), 1.0, "beat 8 once");
    // A grid that starts over (another source) is followed from there.
    for beats in [0.2, 0.9, 1.1] {
        let now = Signals {
            beats,
            ..Signals::SILENT
        };
        bank.tick_with(0.5, 1.0, &now);
    }
    assert_eq!(out(&bank, count), 2.0, "and then beat 1");
    Ok(())
}

#[test]
fn an_lfo_turns_over_at_most_three_times_a_second() {
    assert_eq!(period(1.0, 120.0), 1.0, "a beat at 120 is two a second");
    assert_eq!(period(1.0, 200.0), 2.0, "a beat at 200 is more than three");
    assert_eq!(period(0.25, 120.0), 1.0, "and a quarter beat is eight");
    for bpm in [40.0, 128.0, 174.0, 220.0, 400.0] {
        let turns = bpm / 60.0 / period(0.25, bpm);
        assert!(turns <= FASTEST, "{turns} a second at {bpm}");
    }
}

#[test]
fn an_lfo_eases_over_when_the_bar_line_moves() -> Result<()> {
    // The analyser finds the downbeat three seconds in and changes its mind
    // later. The triangle must not be thrown across its range, and ends up
    // where one that had known all along is.
    let source = lfo(Shape::Triangle, Rate::Beats(4.0));
    let mut found = bank(&EVERY_KIND)?;
    let mut knew = bank(&EVERY_KIND)?;
    for bank in [&mut found, &mut knew] {
        bank.set_reaction(0, reaction(source, 0.0, 0.0, 0.5));
    }
    let (mut last, mut most) = (None, 0.0_f32);
    for frame in 1..=900_u32 {
        let mut now = music(f64::from(frame) / 60.0);
        now.downbeat = match frame {
            0..180 => 0.0,
            180..500 => 3.0,
            _ => 1.0,
        };
        found.tick_with(1.0 / 60.0, 1.0, &now);
        let at = out(&found, 0);
        if let Some(last) = last.replace(at) {
            most = most.max((at - last).abs());
        }
        now.downbeat = 1.0;
        knew.tick_with(1.0 / 60.0, 1.0, &now);
    }
    // Half the 0..2 range up in a second is 1/60 a frame, half as fast
    // again at most while it catches up.
    assert!(most < 0.027, "it jumped by {most} in a frame");
    let (found, knew) = (out(&found, 0), out(&knew, 0));
    assert!((found - knew).abs() < 0.001, "{found}, not {knew}");
    Ok(())
}

#[test]
fn an_lfo_catching_up_with_the_bar_line_still_keeps_to_three_a_second() -> Result<()> {
    // Two beats a turn at 330 BPM is 2.75 a second: a tenth faster is the
    // limit. The square's rising edges are counted while it hurries.
    let mut bank = bank(&EVERY_KIND)?;
    bank.set_reaction(
        0,
        reaction(lfo(Shape::Square, Rate::Beats(2.0)), 0.0, 0.0, 0.5),
    );
    let (mut edges, mut high) = (Vec::new(), true);
    for frame in 0..1200_u32 {
        let now = Signals {
            bpm: 330.0,
            beats: f64::from(frame) / 120.0 * 5.5,
            downbeat: if frame < 60 { 3.0 } else { 0.0 },
            ..Signals::SILENT
        };
        bank.tick_with(1.0 / 120.0, 1.0, &now);
        let up = bank.reaction_value(0).is_some_and(|value| value > 0.5);
        if up && !high {
            edges.push(frame);
        }
        high = up;
    }
    let closest = edges.windows(2).map(|pair| pair[1] - pair[0]).min();
    assert!(
        closest.is_some_and(|frames| frames >= 39),
        "edges {closest:?} frames apart; a third of a second is 40"
    );
    Ok(())
}

#[test]
fn an_lfo_that_swings_both_ways_does() -> Result<()> {
    let mut bank = bank(&EVERY_KIND)?;
    bank.set(0, None, &[1.0]);
    let both = Source::Lfo {
        shape: Shape::Sine,
        rate: Rate::Beats(4.0),
        both: true,
    };
    bank.set_reaction(0, reaction(both, 0.0, 0.0, 0.25));
    let (mut low, mut high) = (9.0_f32, 0.0_f32);
    run(&mut bank, 60, 120, |_, bank| {
        low = low.min(out(bank, 0));
        high = high.max(out(bank, 0));
    });
    assert!(
        (low - 0.5).abs() < 0.01 && (high - 1.5).abs() < 0.01,
        "{low} to {high}"
    );
    Ok(())
}

#[test]
fn a_random_lfo_is_the_same_every_time_and_not_for_two_controls() {
    let line = |seed: u32| -> Vec<f32> {
        (0..64)
            .map(|cycle| Shape::Steps.at(f64::from(cycle) + 0.3, seed))
            .collect()
    };
    assert_eq!(line(1), line(1), "a show drawn twice is drawn the same");
    assert_ne!(line(1), line(2), "two controls do not move as one");
    let mean = line(1).iter().sum::<f32>() / 64.0;
    assert!(
        (0.35..0.65).contains(&mean),
        "spread over the range: {mean}"
    );
}

#[test]
fn a_new_scene_keeps_the_running_reaction_of_a_carried_control() -> Result<()> {
    let mut old = bank(&EVERY_KIND)?;
    let mut new = bank(&EVERY_KIND)?;
    let speed = index(&old, "speed")?;
    old.set_reaction(0, reaction(lfo(Shape::Sine, Rate::Hz(0.5)), 0.0, 0.0, 0.5));
    old.set_reaction(speed, reaction(beat(), 0.0, 0.5, 0.5));
    new.set_reaction(speed, reaction(bass(), 0.0, 0.1, -0.2));
    run(&mut old, 60, 90, |_, _| {});
    new.carry_unchanged_from(&old);
    assert_eq!(new.output(0), old.output(0), "no jump at the hand-over");
    assert_eq!(new.reaction(0), old.reaction(0), "and it goes on reacting");
    assert_eq!(
        new.reaction(speed).map(|r| r.amount),
        Some(-0.2),
        "one of its own wins"
    );
    old.tick_with(1.0 / 60.0, 1.0, &music(1.6));
    new.tick_with(1.0 / 60.0, 1.0, &music(1.6));
    assert_eq!(
        new.output(0),
        old.output(0),
        "from the same point in its turn"
    );
    Ok(())
}

#[test]
fn a_preset_keeps_reactions_and_never_the_moment() -> Result<()> {
    let mut meta = strobe_scene::meta::bank()?;
    let mut bank = bank(&EVERY_KIND)?;
    let hit = index(&bank, "hit")?;
    let brightness = index(&meta, "brightness")?;
    let wild = Reaction {
        source: Source::Lfo {
            shape: Shape::Drift,
            rate: Rate::Hz(0.25),
            both: true,
        },
        ..reaction(beat(), 0.1, 0.2, -0.3)
    };
    let pad = index(&bank, "pad")?;
    bank.set_reaction(0, reaction(bass(), 0.01, 0.25, 0.5));
    bank.set_reaction(hit, reaction(beat(), 0.0, 0.0, 0.5));
    bank.set_reaction(
        pad,
        Reaction {
            axes: Axes::X,
            ..wild
        },
    );
    meta.set_reaction(brightness, wild);
    run(&mut bank, 60, 32, |_, _| {});
    assert!(out(&bank, 0) > 0.7, "it is up when the preset is saved");

    let text = Preset::capture("look", &bank, &meta, Channels::default()).to_text()?;
    assert!(
        text.contains(r#""plain": 0.6"#),
        "the base is saved: {text}"
    );
    let read = Preset::from_text(&text)?;

    let mut fresh = self::bank(&EVERY_KIND)?;
    let mut fresh_meta = strobe_scene::meta::bank()?;
    let mode = index(&fresh, "mode")?;
    fresh.set_reaction(mode, reaction(beat(), 0.0, 0.1, 1.0));
    let problems = read.apply(&mut fresh, &mut fresh_meta);
    assert!(problems.is_empty(), "nothing is refused: {problems:?}");
    for i in 0..bank.defs().len() {
        assert_eq!(fresh.reaction(i), bank.reaction(i), "control {i} as saved");
    }
    assert_eq!(
        fresh_meta.reaction(brightness),
        Some(&wild),
        "and the output's"
    );
    Ok(())
}

#[test]
fn a_preset_from_before_reactions_loads_and_clears_what_it_names() -> Result<()> {
    let mut bank = bank(&EVERY_KIND)?;
    let mut meta = strobe_scene::meta::bank()?;
    let hit = index(&bank, "hit")?;
    for i in [0, 1, hit] {
        bank.set_reaction(i, reaction(beat(), 0.0, 0.1, 0.5));
    }
    let old = r#"{ "name": "old", "scene": { "plain": 1.2 }, "meta_format": 2, "meta": {} }"#;
    let problems = Preset::from_text(old)?.apply(&mut bank, &mut meta);
    assert!(problems.is_empty(), "it loads: {problems:?}");
    assert_eq!(
        bank.reaction(0),
        None,
        "`plain` is as the preset has it: still"
    );
    assert!(
        bank.reaction(1).is_some(),
        "what it does not name is left alone"
    );
    assert!(
        bank.reaction(hit).is_some(),
        "bangs too: it says nothing of them"
    );
    Ok(())
}

#[test]
fn an_entry_that_does_not_read_costs_itself_and_no_more() -> Result<()> {
    let mut bank = bank(&EVERY_KIND)?;
    let mut meta = strobe_scene::meta::bank()?;
    let text = r#"{ "scene": { "plain": 1.0, "eased": 0.5 }, "reactions": {
        "plain": { "on": "telepathy", "amount": 1 },
        "eased": { "on": "lfo", "rate": { "hz": 1e9 }, "amount": 40, "attack": -3, "later": true },
        "ghost": { "on": "event", "event": "drop", "amount": 1 }
    } }"#;
    let preset = Preset::from_text(text)?;
    let problems = preset.apply(&mut bank, &mut meta);
    assert_eq!(
        problems.len(),
        2,
        "the odd one and the stranger: {problems:?}"
    );
    assert_eq!(
        bank.target(0).map(|t| t[0]),
        Some(1.0),
        "values still apply"
    );
    let kept = bank.reaction(1).ok_or_else(|| anyhow!("`eased` reacts"))?;
    assert_eq!(
        (kept.amount, kept.attack),
        (1.0, 0.0),
        "numbers put in range"
    );
    assert_eq!(
        kept.source,
        lfo(Shape::Sine, Rate::Hz(FASTEST)),
        "and the rate capped"
    );
    assert!(
        preset.to_text()?.contains("telepathy"),
        "what it could not read is written back as it was"
    );
    Ok(())
}

#[test]
fn library_startup_reactions_bind_to_every_bundled_scene() -> Result<()> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenes");
    let names = [
        "01-aurora-gradient",
        "02-plasma-pulse",
        "03-kaleido-tunnel",
        "04-voronoi-glass",
        "05-domain-warp",
        "06-feedback-trails",
        "07-reaction-diffusion",
        "08-bloom-orbs",
        "09-sdf-cathedral",
        "10-volume-clouds",
        "11-script-orbits",
        "12-silicon-atlas",
        "13-chromatic-rise",
        "14-electric-bloom",
        "15-neon-ribbon-flow",
        "16-acid-mirror",
        "17-blacklight-carpet",
        "18-vr-neon-horizon",
        "19-vr-orbital-nebula",
        "20-vr-gyroid-temple",
        "21-vr-laser-hall",
        "22-vr-aurora-fjord",
        "23-liquid-chrome",
        "24-midnight-rain",
        "25-ink-bloom",
        "26-event-horizon",
        "27-leviathan",
        "28-paper-theatre",
        "29-cymatic-macro",
        "30-aether-of-escha",
    ];
    for name in names {
        let dir = root.join(format!("{name}.synScene"));
        let folder = strobe_scene::load::SceneFolder::load(&dir)?;
        let mut scene = ControlBank::new(folder.def.controls)?;
        let mut meta = strobe_scene::meta::bank()?;
        let preset =
            Preset::from_text(&std::fs::read_to_string(dir.join("presets/built-in.json"))?)?;
        let count = preset
            .reactions
            .as_ref()
            .map_or(0, std::collections::BTreeMap::len);
        let problems = preset.apply(&mut scene, &mut meta);
        assert!(problems.is_empty(), "{name}: {problems:?}");
        assert!(
            count > 0 && scene.reactions().count() == count,
            "{name}: every reaction must bind"
        );
    }
    Ok(())
}

#[test]
fn cymatic_views_are_explicit_and_do_not_cycle() -> Result<()> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scenes/29-cymatic-macro.synScene");
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("scene.json"))?)?;
    let controls = json["CONTROLS"]
        .as_array()
        .ok_or_else(|| anyhow!("no controls"))?;
    let look = controls
        .iter()
        .find(|control| control["NAME"] == "look")
        .ok_or_else(|| anyhow!("no look"))?;
    assert_eq!(
        look["LABELS"],
        serde_json::json!(["ripples", "rings", "cells", "bands", "streaks"]),
        "the five manual views"
    );
    assert_eq!(look["DEFAULT"], 0, "start on ripples");
    assert!(
        !controls.iter().any(|control| control["NAME"] == "cycle"),
        "no automatic cycling control"
    );
    let shader = std::fs::read_to_string(dir.join("main.glsl"))?;
    assert!(
        !shader.contains("seqLook("),
        "the shader must not switch views on a clock"
    );
    Ok(())
}

#[test]
fn voronoi_default_pan_moves_slowly_without_moving_its_other_axis() -> Result<()> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scenes/04-voronoi-glass.synScene");
    let folder = strobe_scene::load::SceneFolder::load(&dir)?;
    let mut scene = ControlBank::new(folder.def.controls)?;
    let mut meta = strobe_scene::meta::bank()?;
    let preset = Preset::from_text(&std::fs::read_to_string(dir.join("presets/built-in.json"))?)?;
    let problems = preset.apply(&mut scene, &mut meta);
    assert!(problems.is_empty(), "preset applies: {problems:?}");
    let pan = index(&scene, "pan")?;
    let mut low = f32::INFINITY;
    let mut high = f32::NEG_INFINITY;
    for frame in 0..1100 {
        scene.tick_with(1.0 / 60.0, 1.0, &music(f64::from(frame) / 60.0));
        let value = scene.output(pan).copied().unwrap_or_default();
        low = low.min(value[0]);
        high = high.max(value[0]);
        assert!(
            value[1].abs() < 0.0001,
            "vertical pan stays under operator control"
        );
    }
    assert!(
        low < -0.01 && high > 0.01,
        "pan moves both ways: {low}..{high}"
    );
    assert!(
        low >= -0.081 && high <= 0.081,
        "pan remains subtle: {low}..{high}"
    );
    Ok(())
}

/// `source` stepping along `shape`, four steps to a turn, with no glide.
fn stepping(source: Source, shape: Shape, amount: f32) -> Reaction {
    Reaction {
        step: Some(Steps { shape, count: 4 }),
        ..reaction(source, 0.0, 0.0, amount)
    }
}

/// Control 0 of `bank` halfway between each two of the first `beats` beats.
fn between_beats(bank: &mut ControlBank, beats: u32) -> Vec<f32> {
    let mut read = Vec::new();
    // 60 frames a second at 120 BPM: 30 frames a beat.
    run(bank, 60, beats * 30, |frame, bank| {
        if frame % 30 == 15 {
            read.push(out(bank, 0));
        }
    });
    read
}

fn assert_near(what: &str, got: &[f32], want: &[f32]) {
    assert_eq!(got.len(), want.len(), "{what}: {got:?}");
    for (a, b) in got.iter().zip(want) {
        assert!((a - b).abs() < 1.0e-3, "{what}: {got:?}, not {want:?}");
    }
}

#[test]
fn stepping_along_adds_up_and_a_ramp_goes_on_from_the_other_end() -> Result<()> {
    // The range is 0 to 2 and the operator has it at 0.6.
    for (what, shape, amount, want) in [
        ("ramp", Shape::RampUp, 1.0, [0.6, 1.1, 1.6, 0.1, 0.6, 1.1]),
        ("back", Shape::RampUp, -1.0, [0.6, 0.1, 1.6, 1.1, 0.6, 0.1]),
        (
            "half",
            Shape::RampUp,
            0.5,
            [0.6, 0.85, 1.1, 1.35, 0.6, 0.85],
        ),
        (
            "triangle",
            Shape::Triangle,
            0.5,
            [0.6, 1.1, 1.6, 1.1, 0.6, 1.1],
        ),
        ("sine", Shape::Sine, 0.5, [0.6, 1.1, 1.6, 1.1, 0.6, 1.1]),
    ] {
        let mut bank = bank(&EVERY_KIND)?;
        bank.set_reaction(0, stepping(beat(), shape, amount));
        assert_near(what, &between_beats(&mut bank, 6), &want);
        assert_eq!(
            bank.target(0).map(|t| t[0]),
            Some(0.6),
            "{what}: the value is the operator's"
        );
        bank.clear_reaction(0);
        bank.tick(1.0 / 60.0);
        assert_eq!(out(&bank, 0), 0.6, "{what}: and comes back exactly");
    }
    Ok(())
}

#[test]
fn a_turn_starts_where_the_last_one_did_whatever_the_number_of_steps() -> Result<()> {
    // Sixths and tenths added up fall just short of a whole turn, and just
    // short of a ramp's start is its top.
    for count in [1_u16, 3, 6, 7, 10, 49, 64] {
        let mut bank = bank(&EVERY_KIND)?;
        let steps = Steps {
            shape: Shape::RampUp,
            count,
        };
        bank.set_reaction(
            0,
            Reaction {
                step: Some(steps),
                ..reaction(beat(), 0.0, 0.0, 0.5)
            },
        );
        let turn = usize::from(count);
        let read = between_beats(&mut bank, 3 * u32::from(count) + 1);
        for (beat, value) in read.iter().enumerate() {
            let want = 0.6 + (beat % turn) as f32 / f32::from(count);
            assert!(
                (value - want).abs() < 1.0e-3,
                "{count} steps, beat {beat}: {value}, not {want}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_bass_hit_is_one_step_however_long_it_lasts() -> Result<()> {
    let mut bank = bank(&EVERY_KIND)?;
    bank.set_reaction(0, stepping(bass(), Shape::RampUp, 1.0));
    // The bass is already up in the first frame, so it steps there too.
    assert_near(
        "bass",
        &between_beats(&mut bank, 5),
        &[1.1, 1.6, 0.1, 0.6, 1.1],
    );
    Ok(())
}

#[test]
fn a_list_steps_round_from_its_last_option_to_its_first() -> Result<()> {
    let mut bank = bank(&EVERY_KIND)?;
    let mode = index(&bank, "mode")?;
    bank.set_reaction(
        mode,
        Reaction {
            step: Some(Steps {
                shape: Shape::RampUp,
                count: 3,
            }),
            ..reaction(beat(), 0.0, 0.0, 1.0)
        },
    );
    let mut read = Vec::new();
    run(&mut bank, 60, 150, |frame, bank| {
        if frame % 30 == 15 {
            read.push(out(bank, mode));
        }
    });
    assert_near("list", &read, &[3.0, 5.0, 9.0, 3.0, 5.0]);
    Ok(())
}

#[test]
fn a_gliding_step_is_one_curve_at_any_frame_rate_and_keeps_its_place() -> Result<()> {
    let mut curves: Vec<Vec<f32>> = Vec::new();
    for rate in [30_u32, 60, 240] {
        let mut bank = bank(&EVERY_KIND)?;
        let mut set = stepping(beat(), Shape::Triangle, 0.5);
        set.attack = 0.3;
        bank.set_reaction(0, set);
        let mut curve = Vec::new();
        run(&mut bank, rate, rate * 4, |frame, bank| {
            if frame % (rate / 30) == 0 {
                curve.push(out(bank, 0));
            }
        });
        let before = out(&bank, 0);
        // Setting it off by something else leaves it where it had got to.
        set.source = Source::Event { event: Event::Drop };
        bank.set_reaction(0, set);
        bank.tick_with(0.0, 1.0, &music(4.0));
        assert!((out(&bank, 0) - before).abs() < 1.0e-3, "no jump");
        curves.push(curve);
    }
    let Some((first, rest)) = curves.split_first() else {
        return Err(anyhow!("no curves"));
    };
    for other in rest {
        assert_near("glide", other, first);
    }
    Ok(())
}

#[test]
fn a_preset_keeps_stepping_and_one_without_it_falls_back_as_before() -> Result<()> {
    let set = stepping(bass(), Shape::RampUp, 1.0);
    let text = serde_json::to_string(&set)?;
    assert_eq!(serde_json::from_str::<Reaction>(&text)?, set, "{text}");
    let plain = serde_json::to_string(&reaction(bass(), 0.0, 0.1, 0.5))?;
    assert!(!plain.contains("step"), "nothing new is written: {plain}");
    assert_eq!(serde_json::from_str::<Reaction>(&plain)?.step, None);
    for source in [
        lfo(Shape::Sine, Rate::Hz(1.0)),
        Source::Band {
            band: Band::Bass,
            follow: Follow::Level,
        },
    ] {
        let checked = stepping(source, Shape::RampUp, 1.0).checked();
        assert_eq!(checked.step, None, "nothing to step on: {source:?}");
    }
    let mut wild = set;
    wild.step = Some(Steps {
        shape: Shape::Drift,
        count: 0,
    });
    assert_eq!(
        wild.checked().step,
        Some(Steps {
            shape: Shape::Triangle,
            count: 1
        })
    );
    Ok(())
}

#[test]
fn a_curved_ramp_goes_the_whole_way_and_bends_as_it_is_called() -> Result<()> {
    for shape in [Shape::Exponential, Shape::Logarithmic] {
        assert!(shape.at(0.0, 0).abs() < 1.0e-6, "{shape:?} starts at 0");
        assert!(shape.at(0.99999, 0) > 0.999, "{shape:?} ends at 1");
        let heights: Vec<f32> = (0..100)
            .map(|i| shape.at(f64::from(i) / 100.0, 0))
            .collect();
        assert!(
            heights.windows(2).all(|w| matches!(w, [a, b] if a < b)),
            "{shape:?} only rises"
        );
    }
    let half = |shape: Shape| shape.at(0.5, 0);
    assert!(half(Shape::Exponential) < 0.25, "slow, then fast");
    assert!(half(Shape::Logarithmic) > 0.75, "fast, then slow");
    // Stepped along, it goes on from the other end as a straight one does.
    let mut bank = bank(&EVERY_KIND)?;
    bank.set_reaction(0, stepping(beat(), Shape::Exponential, 1.0));
    let read = between_beats(&mut bank, 6);
    let bend = |p: f64| (0.6 + 2.0 * Shape::Exponential.at(p, 0)).rem_euclid(2.0);
    let want: Vec<f32> = [0.0, 0.25, 0.5, 0.75, 0.0, 0.25].map(bend).to_vec();
    assert_near("exponential", &read, &want);
    let text = serde_json::to_string(&stepping(beat(), Shape::Logarithmic, 1.0))?;
    assert!(text.contains(r#""step":"logarithmic""#), "{text}");
    Ok(())
}

// ============================================================================
// Module:       reactions-cost (example)
// Description:  Times a control bank's frame with none, one and forty of its
//               forty controls reacting to the music, and stepping along.
//
// Dependencies: anyhow; strobe-scene (ControlBank, react)
// ============================================================================

//! `reactions-cost`: what reactions add to a frame (D1219).
//!
//! ```text
//! cargo run --release -p strobe-scene --example reactions-cost
//! ```
//!
//! Steps a bank of forty smooth sliders a million frames at a time, over a
//! moving beat, and prints the mean time of one frame, the lowest of seven
//! rounds. "None" is every scene nobody made react. Stepping, the LFOs in the mix
//! stay LFOs (D1358).

use std::hint::black_box;
use std::time::Instant;

use strobe_scene::control::react::{Band, Event, Follow, Rate, Shape, Source, Steps};
use strobe_scene::control::{ControlBank, Reaction, Signals};
use strobe_scene::scene::SceneDef;

const CONTROLS: usize = 40;
const FRAMES: u32 = 1_000_000;
const ROUNDS: usize = 7;
const DT: f32 = 1.0 / 60.0;

fn bank(reacting: usize, step: Option<Steps>) -> anyhow::Result<ControlBank> {
    let controls: Vec<String> = (0..CONTROLS)
        .map(|n| format!(r#"{{ "NAME": "c{n}", "TYPE": "slider smooth", "PARAMS": 0.1 }}"#))
        .collect();
    let json = format!(r#"{{ "CONTROLS": [ {} ] }}"#, controls.join(","));
    let mut bank = ControlBank::new(SceneDef::parse(&json, "cost")?.controls)?;
    let sources = [
        Source::Band {
            band: Band::Bass,
            follow: Follow::Hits,
        },
        Source::Event { event: Event::Beat },
        Source::Lfo {
            shape: Shape::Sine,
            rate: Rate::Beats(4.0),
            both: true,
        },
    ];
    let defs = bank.shared_defs();
    for ((index, def), source) in defs
        .iter()
        .enumerate()
        .take(reacting)
        .zip(sources.iter().cycle())
    {
        let reaction = Reaction::new(*source, def, &[0.5; 3]);
        bank.set_reaction(index, Reaction { step, ..reaction });
    }
    Ok(bank)
}

fn main() -> anyhow::Result<()> {
    println!("a frame of {CONTROLS} controls, ns, the lowest of {ROUNDS} rounds of {FRAMES}");
    let along = Steps {
        shape: Shape::Exponential,
        count: 16,
    };
    for (reacting, step) in [
        (0, None),
        (1, None),
        (CONTROLS, None),
        (CONTROLS, Some(along)),
    ] {
        let mut bank = bank(reacting, step)?;
        let mut best = f64::INFINITY;
        for _ in 0..ROUNDS {
            let start = Instant::now();
            for frame in 0..FRAMES {
                let beats = f64::from(frame) * f64::from(DT) * 2.0;
                let kick = 1.0 - beats.fract() as f32;
                let signals = Signals {
                    levels: [kick; Band::COUNT],
                    hits: [kick * kick; Band::COUNT],
                    beats,
                    ..Signals::SILENT
                };
                bank.tick_with(black_box(DT), black_box(1.0), &signals);
                black_box(bank.output(0));
            }
            best = best.min(start.elapsed().as_secs_f64() * 1e9 / f64::from(FRAMES));
        }
        let does = if step.is_some() {
            "stepping"
        } else {
            "reacting"
        };
        println!("{reacting:>3} {does}: {best:7.1}");
    }
    Ok(())
}

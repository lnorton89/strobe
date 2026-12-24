// ============================================================================
// Module:       listen (example)
// Description:  Prints what the analyser makes of an audio input, once a
//               second. Keeps no sound.
//
// Dependencies: strobe-audio (capture), anyhow
// ============================================================================

//! `cargo run --release -p strobe-audio --example listen -- [input|output] [seconds]`
//!
//! Listens to the default input, or to what the computer plays, and prints
//! one line a second: the loudest RMS in dBFS, how much of the second the
//! analyser called music, the mean level, the beats so far and the tempo. It
//! answers "is it hearing anything?" for a room, a microphone or a cable
//! (D1227). Only these numbers leave the analyser.

use anyhow::Result;
use std::time::{Duration, Instant};
use strobe_audio::capture::{Capture, CaptureConfig, DeviceChoice};
use strobe_audio::{AudioFrame, Layout};

/// Between two looks at the analyser's latest frame.
const LOOK: Duration = Duration::from_millis(10);

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let device = match args.next().as_deref() {
        Some("output") => DeviceChoice::DefaultLoopback,
        Some(_) | None => DeviceChoice::DefaultInput,
    };
    let seconds: u32 = args.next().map_or(Ok(20), |text| text.parse())?;
    let layout = Layout::default();
    let capture = Capture::start(CaptureConfig { device, layout })?;
    let mut frame = AudioFrame::silent(layout);
    println!("second  peak dBFS  music  level  beats  bpm (confidence)");
    for second in 1..=seconds {
        let until = Instant::now() + Duration::from_secs(1);
        let (mut peak, mut playing, mut level, mut looks) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
        while Instant::now() < until {
            capture.snapshot_into(&mut frame);
            peak = peak.max(frame.energy[0]);
            playing += if frame.playing { 1.0 } else { 0.0 };
            level += frame.scalar("syn_Level").unwrap_or(0.0);
            looks += 1.0;
            std::thread::sleep(LOOK);
        }
        let scalar = |name: &str| frame.scalar(name).unwrap_or(0.0);
        println!(
            "{second:6}  {:9.1}  {:5.2}  {:5.2}  {:5}  {:.1} ({:.2})",
            20.0 * peak.max(1e-9).log10(),
            playing / looks,
            level / looks,
            scalar("syn_BeatTime"),
            scalar("syn_BPM"),
            scalar("syn_BPMConfidence"),
        );
    }
    Ok(())
}

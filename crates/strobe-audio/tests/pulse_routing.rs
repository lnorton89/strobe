// ============================================================================
// Module:       pulse_routing (integration test)
// Description:  Exercise Linux output and application monitors on a test server.
// Dependencies: strobe-audio, anyhow
// ============================================================================

//! Opt-in real sound-server test. Set `STROBE_TEST_PULSE_SINK` to an isolated
//! default PulseAudio or PipeWire-Pulse sink and provide ffmpeg on PATH.

#![cfg(all(target_os = "linux", feature = "capture"))]

use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use strobe_audio::Layout;
use strobe_audio::capture::{
    Capture, CaptureConfig, DeviceChoice, MAX_CHANNELS, MAX_CHUNK_FRAMES, list_devices,
};

struct Player(Child);
impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn player(sink: &str, name: &str, frequency: u32) -> Result<Player> {
    Ok(Player(
        Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-re",
                "-f",
                "lavfi",
                "-i",
                &format!("sine=frequency={frequency}:sample_rate=48000"),
                "-f",
                "pulse",
                "-name",
                name,
                "-device",
                sink,
                sink,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    ))
}

fn levels(choice: DeviceChoice) -> Result<(f64, f64)> {
    let capture = Capture::start(CaptureConfig {
        device: choice,
        layout: Layout::default(),
    })?;
    let tap = capture.audio_tap();
    tap.set_wanted(true);
    let mut buffer = vec![0.0; MAX_CHANNELS * MAX_CHUNK_FRAMES];
    let until = Instant::now() + Duration::from_secs(5);
    let mut n = 0_usize;
    let mut a_total = 0.0_f64;
    let mut b_total = 0.0_f64;
    while Instant::now() < until {
        if let Some(chunk) = tap.next_chunk(&mut buffer) {
            // Each chunk has its own phase: the tap may drop chunks under load.
            // Short chunks do not resolve the two frequencies well enough.
            if chunk.frames < 256 {
                continue;
            }
            let mut a = (0.0_f64, 0.0_f64);
            let mut b = (0.0_f64, 0.0_f64);
            for (i, frame) in buffer[..chunk.frames * usize::from(chunk.channels)]
                .chunks(usize::from(chunk.channels))
                .enumerate()
            {
                let value = f64::from(frame[0]);
                let phase = std::f64::consts::TAU * i as f64 / f64::from(chunk.sample_rate);
                a.0 += value * (phase * 440.0).cos();
                a.1 += value * (phase * 440.0).sin();
                b.0 += value * (phase * 1300.0).cos();
                b.1 += value * (phase * 1300.0).sin();
            }
            a_total += a.0.hypot(a.1);
            b_total += b.0.hypot(b.1);
            n += chunk.frames;
        } else {
            thread::sleep(Duration::from_millis(5));
        }
    }
    if n == 0 {
        return Err(anyhow!("monitor delivered no sufficiently long chunks"));
    }
    Ok((a_total / n as f64, b_total / n as f64))
}

#[test]
fn output_and_individual_application_streams() -> Result<()> {
    let Ok(sink) = std::env::var("STROBE_TEST_PULSE_SINK") else {
        return Ok(());
    };
    let _a = player(&sink, "Strobe test 440 Hz", 440)?;
    let _b = player(&sink, "Strobe test 1300 Hz", 1300)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let (a, b, output) = loop {
        let devices = list_devices()?;
        let a = devices
            .iter()
            .find(|d| d.name == "Strobe test 440 Hz (application)");
        let b = devices
            .iter()
            .find(|d| d.name == "Strobe test 1300 Hz (application)");
        let output = devices
            .iter()
            .find(|d| d.id == format!("pulse-monitor:{sink}.monitor"));
        if let (Some(a), Some(b), Some(output)) = (a, b, output) {
            break (a.id.clone(), b.id.clone(), output.id.clone());
        }
        if Instant::now() >= deadline {
            return Err(anyhow!("test streams or output monitor not enumerated"));
        }
        thread::sleep(Duration::from_millis(50));
    };
    let (a440, a1300) = levels(DeviceChoice::ById(a)).context("capture the first application")?;
    let (b440, b1300) = levels(DeviceChoice::ById(b)).context("capture the second application")?;
    let (mix440, mix1300) = levels(DeviceChoice::ById(output)).context("capture the output")?;
    let (default440, default1300) =
        levels(DeviceChoice::DefaultLoopback).context("capture the default output")?;
    assert!(
        a440 > 0.01 && a1300 < a440 * 0.2,
        "first application: 440={a440}, 1300={a1300}"
    );
    assert!(
        b1300 > 0.01 && b440 < b1300 * 0.2,
        "second application: 440={b440}, 1300={b1300}"
    );
    assert!(
        mix440 > 0.01 && mix1300 > 0.01,
        "output: 440={mix440}, 1300={mix1300}"
    );
    assert!(
        default440 > 0.01 && default1300 > 0.01,
        "default output: 440={default440}, 1300={default1300}"
    );
    Ok(())
}

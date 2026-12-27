// ============================================================================
// Module:       pulse_routing (integration test)
// Description:  Captures outputs and applications from a real sound server,
//               through restarts, output changes and an unplugged output.
//
// Dependencies: strobe-audio, anyhow; ffmpeg and pactl on PATH
// ============================================================================

//! Opt-in, because it changes the server's default output and input and plays
//! tones: set `STROBE_TEST_PULSE=1` with a server of its own, never a
//! desktop's. PulseAudio needs no hardware for it:
//!
//! ```text
//! export XDG_RUNTIME_DIR=$(mktemp -d); unset PULSE_SERVER
//! pulseaudio -n --exit-idle-time=-1 --daemonize -L module-native-protocol-unix
//! STROBE_TEST_PULSE=1 cargo test -p strobe-audio --test pulse_routing -- --nocapture
//! pulseaudio --kill
//! ```
//!
//! The same against `pipewire`, `wireplumber` and `pipewire-pulse` (D1363).

#![cfg(all(target_os = "linux", feature = "capture"))]

use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use strobe_audio::Layout;
use strobe_audio::capture::{
    AudioTap, Capture, CaptureConfig, DeviceChoice, MAX_CHANNELS, MAX_CHUNK_FRAMES, list_devices,
};

/// The tone each source plays, in Hz, by its place in [`Heard`].
const PLAYER: usize = 0;
const OTHER: usize = 1;
const MICROPHONE: usize = 2;
const TONES: [u32; 3] = [440, 1300, 3100];
/// The mean amplitude of each of [`TONES`].
type Heard = [f64; 3];
/// ffmpeg's sine is an eighth of full scale, so half of that in this measure.
const AUDIBLE: f64 = 0.01;
/// Longer than the capture's retry, with room for a slow machine.
const SOON: Duration = Duration::from_secs(8);

/// One application playing one tone until dropped.
struct Player(Child);

impl Player {
    fn start(name: &str, tone: usize, sink: &str) -> Result<Self> {
        let hz = TONES.get(tone).context("a tone")?;
        let child = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-re", "-f", "lavfi"])
            .args(["-i", &format!("sine=frequency={hz}:sample_rate=48000")])
            .args(["-f", "pulse", "-name", name, "-device", sink, sink])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("ffmpeg")?;
        Ok(Self(child))
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn pactl(args: &[&str]) -> Result<String> {
    let output = Command::new("pactl").args(args).output().context("pactl")?;
    ensure!(
        output.status.success(),
        "pactl {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

/// A pretend output, unplugged when dropped.
struct Output(String);

impl Output {
    fn plug_in(name: &str) -> Result<Self> {
        let argument = format!("sink_name={name}");
        pactl(&["load-module", "module-null-sink", &argument]).map(Self)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        let _ = pactl(&["unload-module", &self.0]);
    }
}

/// An open capture and what it hears.
struct Listener {
    capture: Capture,
    tap: AudioTap,
    buffer: Vec<f32>,
}

impl Listener {
    fn to(device: DeviceChoice) -> Result<Self> {
        let layout = Layout::default();
        let capture = Capture::start(CaptureConfig { device, layout })?;
        let tap = capture.audio_tap();
        tap.set_wanted(true);
        let buffer = vec![0.0; MAX_CHANNELS * MAX_CHUNK_FRAMES];
        Ok(Self {
            capture,
            tap,
            buffer,
        })
    }

    /// What is heard from now on, for `span`. Nothing at all is silence.
    fn hears(&mut self, span: Duration) -> Heard {
        while self.tap.next_chunk(&mut self.buffer).is_some() {}
        let until = Instant::now() + span;
        let mut frames = 0_usize;
        let mut totals = Heard::default();
        while Instant::now() < until {
            let Some(chunk) = self.tap.next_chunk(&mut self.buffer) else {
                thread::sleep(Duration::from_millis(5));
                continue;
            };
            // Each chunk has its own phase, because the tap may drop some, and
            // a short one does not tell the tones apart.
            if chunk.frames < 256 {
                continue;
            }
            let channels = usize::from(chunk.channels);
            for (total, hz) in totals.iter_mut().zip(TONES) {
                let step = std::f64::consts::TAU * f64::from(hz) / f64::from(chunk.sample_rate);
                let (mut across, mut up) = (0.0_f64, 0.0_f64);
                for (n, frame) in self.buffer.chunks(channels).take(chunk.frames).enumerate() {
                    let value = f64::from(frame.first().copied().unwrap_or(0.0));
                    let phase = step * n as f64;
                    across += value * phase.cos();
                    up += value * phase.sin();
                }
                *total += across.hypot(up);
            }
            frames += chunk.frames;
        }
        totals.map(|total| total / frames.max(1) as f64)
    }

    /// Waits until exactly `wanted` is heard, [`SOON`] at most.
    fn settles_on(&mut self, wanted: &[usize], when: &str) -> Result<()> {
        let deadline = Instant::now() + SOON;
        loop {
            let heard = self.hears(Duration::from_millis(500));
            let loudest = heard.iter().copied().fold(0.0, f64::max);
            let right = heard.iter().enumerate().all(|(tone, level)| {
                if wanted.contains(&tone) {
                    *level > AUDIBLE
                } else {
                    *level < AUDIBLE.max(loudest * 0.2)
                }
            });
            if right {
                println!("{when}: {heard:.4?}, {:?}", self.capture.status().device);
                return Ok(());
            }
            ensure!(
                Instant::now() < deadline,
                "{when}: wanted {wanted:?}, heard {heard:.4?}, {:?}",
                self.capture.status()
            );
        }
    }

    /// Checks that nothing is heard for as long as a fallback could take.
    fn stays_silent(&mut self, when: &str) -> Result<()> {
        // What was on its way when the source went.
        thread::sleep(Duration::from_millis(300));
        let heard = self.hears(Duration::from_secs(4));
        println!("{when}: {heard:.4?}, {:?}", self.capture.status().state);
        ensure!(
            heard.iter().all(|level| *level < AUDIBLE / 10.0),
            "{when}: heard {heard:.4?}, the microphone being the last"
        );
        Ok(())
    }
}

/// The id of the one device called `name`, once it is listed.
fn listed(name: &str) -> Result<DeviceChoice> {
    let deadline = Instant::now() + SOON;
    loop {
        let devices = list_devices()?;
        let mut named = devices.iter().filter(|device| device.name == name);
        if let Some(device) = named.next() {
            ensure!(named.next().is_none(), "`{name}` is listed once");
            return Ok(DeviceChoice::ById(device.id.clone()));
        }
        ensure!(Instant::now() < deadline, "`{name}` in {devices:?}");
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_capture_follows_what_was_chosen_and_nothing_else() -> Result<()> {
    if std::env::var_os("STROBE_TEST_PULSE").is_none() {
        eprintln!("skipped: STROBE_TEST_PULSE is not set (see the top of this file)");
        return Ok(());
    }
    let _first = Output::plug_in("first")?;
    let second = Output::plug_in("second")?;
    let _room = Output::plug_in("room")?;
    pactl(&["set-default-sink", "first"])?;
    // The default input, playing a tone of its own: the microphone nobody chose.
    pactl(&["set-default-source", "room.monitor"])?;
    let _microphone = Player::start("Room", MICROPHONE, "room")?;
    let player = Player::start("Player", PLAYER, "first")?;
    let other = Player::start("Other", OTHER, "first")?;

    let app = listed("Player (application)")?;
    Listener::to(listed("Other (application)")?)?.settles_on(&[OTHER], "one application")?;
    let mut to_app = Listener::to(app)?;
    to_app.settles_on(&[PLAYER], "another application")?;
    let mut to_default = Listener::to(DeviceChoice::DefaultLoopback)?;
    to_default.settles_on(&[PLAYER, OTHER], "the default output")?;

    drop(player);
    to_app.stays_silent("the application has closed")?;
    let player = Player::start("Player", PLAYER, "second")?;
    to_app.settles_on(&[PLAYER], "it plays again, on another output")?;

    // PipeWire moves what plays on the old default along with it.
    drop(other);
    pactl(&["set-default-sink", "second"])?;
    to_default.settles_on(&[PLAYER], "the default output has changed")?;
    let _other = Player::start("Other", OTHER, "first")?;

    let monitor = DeviceChoice::ById("pulse-monitor:second.monitor".to_owned());
    let mut to_second = Listener::to(monitor)?;
    to_second.settles_on(&[PLAYER], "an output by name")?;
    drop(player);
    drop(second);
    to_second.stays_silent("the output is unplugged")?;
    to_default.settles_on(&[OTHER], "the default output is the one left")
}

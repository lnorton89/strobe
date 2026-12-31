# strobe-audio

Turns sound into the values an SSF scene reads: the scalar `syn_*` audio
uniforms (levels, hits, BPM and beat events, per band), the `syn_Spectrum`
and `syn_LevelTrail` textures, and the Shadertoy audio texture. The analysis
is pure DSP with no I/O, threads or clock, so it is deterministic and tested
from synthetic signals. An optional `capture` feature (on by default) adds
live capture from an audio device.

## Role in the workspace

- **Depends on:** `strobe-scene` (only for the uniform names in
  `strobe_scene::audio::SCALARS` and their silent values), `realfft`.
  With the `capture` feature it also uses `log`, `thiserror`, `cpal`, `rtrb` and
  `arc-swap`.
- **Depended on by:** `strobe-app`, and `strobe-web` without `capture` (the
  analyser in the browser sandbox, D524).
- **Does not:** depend on `strobe-gfx` or touch GL. It produces an
  `AudioFrame` and the app hands the values to the player. What
  plays with no input open is the app's policy (D61, D1227).

## Main types / entry points

| Item | What |
|---|---|
| `Analyzer` | The pure analyser. `push(samples)`, then `analyze(dt)` returns the latest `&AudioFrame`. Also `set_reactivity`, `set_audio_speed`, `tap`, `nudge_bpm`, `hold_bpm`, `set_round_taps`, `clear_manual_tempo`. `FFT_LEN` is 2048 and `HOP` is 512. |
| `AudioFrame`, `Layout` | One snapshot: `scalars` (in `SCALARS` order, `scalar(name)` looks one up), `spectrum`, `level_trail` and `shadertoy` buffers. `Layout` sizes the textures (default 1024 / 256 / 512 texels for the spectrum, level trail and Shadertoy row). |
| `Band`, `BandLayout`, `BAND_COUNT` | The four bands: Bass, Mid, MidHigh, High. |
| `window::Window`, `Pick`, `Edge` | The operator's frequency window (D1330): measured like a band after `Analyzer::set_window` or `Capture::set_window`, and read from `AudioFrame::window` as `[level, hits]`. Not a uniform. |
| `BPM_MIN`, `BPM_MAX`, `BPM_DEFAULT` | 50, 220 and 120. |
| `AudioFrame::downbeat`, `downbeat::Downbeat` | `[offset, confidence]`: a bar starts when `AudioFrame::grid_beats` reaches `4n + offset`. Confidence 0 means no estimate (D233). Not a uniform. |
| `events::EventDetector`, `song::SongDetector` | Breakdown and drop events from the frame's raw bass and total energies (D226), and a song change from a gap or a held new tempo (D237). Pure, stepped by the app once a frame. |
| `offline::run` | Drives an `Analyzer` over a finished buffer at a fixed frame rate, calling back per frame. Used by tests and the tuning example. |
| `capture::Capture` | (feature `capture`) `start` fails if no device opens; `start_resilient` needs no device: it serves silence and retries every 2 s, and fails only if its thread cannot start. `latest()` is one wait-free load; `state()`, `status()`, `select_device`, `tap`, `nudge_bpm`, `set_held_bpm`, `set_round_taps`, `set_reactivity` and `set_audio_speed` are safe to call from a UI thread. |
| `capture::AudioTap`, `TapChunk`, `TapFeed` | (feature `capture`) What the capture stream hears, every channel (up to 16) at its rate, for a sender that carries the sound (D1100). Linux sound-server monitors arrive as stereo at 48 kHz (D1363). `Capture::audio_tap()` gives it, switched off: the audio callback does one atomic load until `set_wanted(true)`. Lock-free, pre-allocated queues that drop and count (`dropped()`) when full; `next_chunk` never waits. |
| `capture::list_devices`, `DeviceChoice`, `DeviceInfo` | Device listing and selection. Windows outputs, and from a Linux sound server outputs and playing applications, are listed as `DeviceKind::Loopback` (D1363). |
| `CaptureState` | `Running`, `Recovering` or `SilentFallback`. |

## Usage

Offline analysis and live capture, both against the current API (this
compiles and runs; with no audio device the capture handle reports
`SilentFallback`):

```rust
use strobe_audio::capture::{Capture, CaptureConfig};
use strobe_audio::{Analyzer, offline};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Offline: feed a buffer through the analyser at 60 frames a second.
    let mut analyzer = Analyzer::new(48_000);
    let samples = vec![0.0_f32; 48_000]; // one second of silence
    let mut last_bpm = 0.0;
    offline::run(&mut analyzer, &samples, 60.0, |_seconds, frame| {
        last_bpm = frame.scalar("syn_BPM").unwrap_or(0.0);
    });
    println!("syn_BPM after silence: {last_bpm}");

    // Live: never fails for lack of a device; serves silence and retries.
    let capture = Capture::start_resilient(CaptureConfig::default())?;
    let frame = capture.latest(); // wait-free, safe every render frame
    println!("{:?}, {} scalars", capture.state(), frame.scalars.len());
    Ok(())
}
```

Three examples are worth knowing (`listen` prints what a microphone or the
computer's own output is taken for, once a second, and keeps no sound):

```bash
# WAV in, CSV of every audio uniform per frame out ("-" writes to stdout)
cargo run --release -p strobe-audio --example wav-analyze -- track.wav out.csv --fps 60
# Per-call CPU cost of Analyzer::analyze on a busy synthetic signal
cargo run --release -p strobe-audio --example analyze-cost
cargo run --release -p strobe-audio --example listen -- input 20
```

## Testing

```bash
cargo test -p strobe-audio
cargo test -p strobe-audio --no-default-features   # pure DSP, no system audio library
```

The tests are unit and behaviour tests on synthetic signals (kick patterns,
band isolation, silence, value ranges, frame-rate independence, texture
shapes, tap tempo and nudge) plus capture tests that need no device:
starting with a missing device is an error rather than a panic. No GPU or
audio hardware is required. On Linux the default build links ALSA through
`cpal`, and PulseAudio for what the computer plays (D1363), so it needs both
libraries' development headers; `--no-default-features`
avoids that.

`tests/ground_truth.rs` generates 24 tracks (kick, clap, hat, bass, chord and
pad voices, a tempo map, noise and reverb, breakdowns) with known beat and
bar times, runs them through `Analyzer` and `EventDetector`, prints the
scores as a table (`cargo test -p strobe-audio --test ground_truth --
--nocapture`) and holds each case to bounds. Nothing is committed: the audio
is arithmetic, the same every run (D1124).

## Design notes

- **Two clocks** (D20): spectral analysis runs on audio time (one step per
  512-sample hop) and only writes targets; `analyze(dt)` then glides and
  decays toward them on the caller's `dt`. Hits keep the peak of every hop
  since the last call so a slow render loop cannot miss a kick.
- **Tempo by autocorrelation comb with an octave prior** (D21), 50 to 220
  BPM. A track near the range edges can still report double or half time,
  which tap tempo and nudge exist to override.
- **Capture is one thread that owns the stream** (D22): the audio callback
  feeds a lock-free ring, the analysis thread runs at about 100 Hz and
  publishes through `ArcSwap`, and the render thread only does an atomic
  load. Device loss is handled in the worker (`Running`, `Recovering`,
  `SilentFallback`).
- **Texture widths are a `Layout`, not constants** (D23), because the layout
  real scenes expect is unverified (Q10).
- **Numbers are tuned by ear, not matched to Synesthesia**: tests pin ranges
  and shapes, not exact values.

## Status and known gaps

Open work for this crate is tracked in
[`IMPLEMENTATION_BACKLOG.md`](../../docs/IMPLEMENTATION_BACKLOG.md) under the
IDs given here; a gap with no ID is by design, with its decision named.

- Built and wired into the app (phase 3, D61): capture, or
  silence with no input open (D1227), textures uploaded each frame, settings UI
  ([`ROADMAP.md`](../../docs/ROADMAP.md)). The bench uses the synthetic
  stand-in for the levels and the textures alike (D496).
- Live capture has run on the T480 (the Realtek microphone at 48 kHz) and
  the AMD desktop (Tasks A1 and A2, where it found and then confirmed the
  fix for a reopen loop, D266). A failed stream is reopened on a backoff
  from 100 ms to 2 s rather than on a device-change notification (D61,
  D266). A device that is removed and returns, with or without an error, and
  one that fails on every open, are proved against an injected device
  (`capture::loss`, D1001); a USB input pulled mid-show on real hardware is
  still to do (backlog R-01).
- Input channels and an audio delay are chosen per device (D960) and
  tested on synthetic buffers; a real multichannel interface is not (backlog R-01).
- The spectrum is 1024 texels, Synesthesia's width (D269). The channel
  meanings are assumptions not yet checked against Synesthesia (Q10 in
  [`OPEN_QUESTIONS.md`](../../docs/OPEN_QUESTIONS.md), backlog C-07): raw
  linear 0 to Nyquist, juiced log 30 Hz to 16 kHz, trail index 0 newest.
- The downbeat estimate (`downbeat`, D233) says which beat starts a bar
  from each beat's bass rise (D1124: its rise from the beat before, not its
  level) and band-profile rise, with a confidence that stays near zero when
  every beat sounds alike; it is given up when the grid loses the music and
  its tempo wanders. The song detector (`song`, D237) hears a gap or a held
  new tempo, and the event detector (`events`, D226) hears drops and
  breakdowns. All three are tested on synthetic audio and the bars and events
  are scored on 24 generated tracks with known beats
  (`tests/ground_truth.rs`), and on one real track by hand (D1228 to D1233);
  more real music is wanted (backlog P-01, P-02, M-05). Some generated patterns (a rock beat with no bass line,
  a one-drop, drum and bass at the app's call rate) are still read confidently
  and wrong (D1155, backlog P-27). The playlist clock counts bars on `clockgrid`'s own
  grid, carried as `AudioFrame::grid_beats`, not on `syn_BeatTime` (D1128);
  the bar estimate's change cue reads sixteen log-spaced bins (D1129); `TempoReading` leans the
  tempo to the faster or slower octave (D1130).

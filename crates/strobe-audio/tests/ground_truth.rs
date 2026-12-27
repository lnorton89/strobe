// ============================================================================
// Module:       ground_truth (integration test)
// Description:  A corpus of generated tracks with known beat and downbeat
//               times, run through the real analyser and event detector,
//               scored, printed as a table and held to bounds.
//
// Dependencies: anyhow; strobe-audio (Analyzer, offline, events)
// ============================================================================

//! Ground truth for the beat, downbeat and structure detectors (backlog
//! P-01, P-02, D1124).
//!
//! The detectors were tuned on a few synthetic kick patterns and have never
//! heard music we may use. This is the part that needs none: a corpus of
//! tracks *generated here*, bit for bit the same on every run, each built
//! from a tempo map and a pattern so the time of every beat and every
//! downbeat is known exactly. Each goes through the analyser the way the
//! render loop drives it ([`strobe_audio::offline::run`]), and what the
//! playlist clock hears is scored against the truth:
//!
//! - **beats:** the steps of `syn_BeatTime`, the counter the clock counts
//!   beats on, against the true beats, F-measure within +-70 ms (the usual
//!   window), after the first five seconds; and the median lead or lag;
//! - **tempo:** `syn_BPM` against the true tempo at that moment, as a share,
//!   and with an octave (half or double) forgiven;
//! - **downbeats:** each detected beat that lands on a true beat is a bar
//!   start or not as the app's `BeatReader` would say (the frame's downbeat
//!   offset when its confidence is 0.5 or more, the counter's zero
//!   otherwise), and that is compared with the truth;
//! - **time to lock:** the first true beat from which eight in a row are
//!   matched, and the first matched beat from which eight in a row have the
//!   right bar and a confident estimate;
//! - **structure:** the [`EventDetector`] fed the analyser's raw energies,
//!   as the show does, against the true breakdown and drop.
//!
//! What this is not: music. A synthesised kick, clap, hat, bass, chord and
//! pad are cleaner and more regular than a recording, so these numbers are
//! an upper bound on real material and a regression guard, not an accuracy
//! claim. Run it with `--nocapture` to print the table.

use std::f64::consts::TAU;

use anyhow::{Result, anyhow, ensure};
use strobe_audio::events::{Event, EventDetector};
use strobe_audio::{Analyzer, AudioFrame, TempoReading, offline};

/// Sample rate of the corpus.
const RATE: u32 = 48_000;

/// Frames a second of the simulated render loop.
const FPS: f32 = 60.0;

/// A detected beat is right when within this many seconds of a true one.
const WINDOW: f64 = 0.07;

/// The first seconds of every track are not scored: nothing can lock
/// before it has heard a few beats.
const SETTLE: f64 = 5.0;

/// A breakdown or a drop is heard within this many seconds of the truth.
const EVENT_LATE: f64 = 4.0;

/// Matched beats in a row that make a lock, and true bars in a row found.
const LOCK_RUN: usize = 8;
const BAR_LOCK_RUN: usize = 3;

/// The confidence from which the app's `BeatReader` uses the downbeat.
const DOWNBEAT_CONFIDENCE: f32 = 0.5;

// ---------------------------------------------------------------------------
// Tempo maps.
// ---------------------------------------------------------------------------

/// How fast the music goes.
#[derive(Clone, Copy)]
enum Tempo {
    /// A fixed tempo.
    Steady(f64),
    /// A linear ramp from the first tempo to the second over so many
    /// seconds, steady at the second after.
    Ramp(f64, f64, f64),
    /// The first tempo for so many beats, then the second at once: the next
    /// track of a set.
    Step(f64, f64, f64),
}

impl Tempo {
    /// The time in seconds, from the first beat, of beat position `beat`.
    fn time_of(self, beat: f64) -> f64 {
        match self {
            Tempo::Steady(bpm) => beat * 60.0 / bpm,
            Tempo::Step(from, to, at) => {
                beat.min(at) * 60.0 / from + (beat - at).max(0.0) * 60.0 / to
            }
            Tempo::Ramp(from, to, over) => {
                let slope = (to - from) / over;
                let ramp_beats = (from * over + slope * over * over / 2.0) / 60.0;
                if beat >= ramp_beats {
                    over + (beat - ramp_beats) * 60.0 / to
                } else {
                    // Beats(t) = (from t + slope t^2 / 2) / 60, solved for t.
                    let a = slope / 120.0;
                    let b = from / 60.0;
                    (-b + (b * b + 4.0 * a * beat).sqrt()) / (2.0 * a)
                }
            }
        }
    }

    /// The tempo at `seconds` from the first beat.
    fn bpm_at(self, seconds: f64) -> f64 {
        match self {
            Tempo::Steady(bpm) => bpm,
            Tempo::Step(from, to, at) => {
                if seconds < at * 60.0 / from {
                    from
                } else {
                    to
                }
            }
            Tempo::Ramp(from, to, over) => from + (to - from) * (seconds / over).clamp(0.0, 1.0),
        }
    }
}

// ---------------------------------------------------------------------------
// Synthesis.
// ---------------------------------------------------------------------------

/// A deterministic noise source, -1 to 1.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 8_388_608.0 - 1.0
    }
}

/// A kick: a decaying 55 Hz sine with a pitch drop.
fn kick(amp: f32, hz: f32, tau: f32) -> Vec<f32> {
    let rate = RATE as f32;
    (0..(0.4 * rate) as usize)
        .map(|n| {
            let t = n as f32 / rate;
            let phase = std::f32::consts::TAU * (hz * t + 12.0 * (1.0 - (-t * 40.0).exp()) / 40.0);
            amp * (-t / tau).exp() * phase.sin()
        })
        .collect()
}

/// Noise with its low end taken out (a difference), decaying with `tau`.
fn hiss(noise: &mut Noise, amp: f32, tau: f32, seconds: f32) -> Vec<f32> {
    let rate = RATE as f32;
    let mut last = 0.0_f32;
    (0..(seconds * rate) as usize)
        .map(|n| {
            let t = n as f32 / rate;
            let now = noise.next();
            let out = now - last;
            last = now;
            amp * 0.5 * out * (-t / tau).exp()
        })
        .collect()
}

/// A clap or snare: a hiss and a short body at 190 Hz.
fn clap(noise: &mut Noise, amp: f32) -> Vec<f32> {
    let rate = RATE as f32;
    let mut out = hiss(noise, amp, 0.05, 0.2);
    for (n, slot) in out.iter_mut().enumerate() {
        let t = n as f32 / rate;
        *slot += amp * 0.4 * (-t / 0.06).exp() * (std::f32::consts::TAU * 190.0 * t).sin();
    }
    out
}

/// A held tone of the given partials: a soft attack, `seconds` long, with a
/// decay time constant (`f32::INFINITY` for a held pad).
fn voice(freqs: &[f32], amp: f32, seconds: f32, tau: f32) -> Vec<f32> {
    let rate = f64::from(RATE);
    let attack = 0.02_f32;
    let release = 0.03_f32;
    (0..(seconds * RATE as f32) as usize)
        .map(|n| {
            let t = n as f32 / RATE as f32;
            let fade = (t / attack).min(1.0) * ((seconds - t) / release).clamp(0.0, 1.0);
            let body: f64 = freqs
                .iter()
                .map(|&f| {
                    let phase = TAU * f64::from(f) * n as f64 / rate;
                    phase.sin() + 0.4 * (2.0 * phase).sin()
                })
                .sum();
            amp * fade * (-t / tau).exp() * body as f32 / freqs.len().max(1) as f32
        })
        .collect()
}

/// A drum or tone that goes on the beat.
#[derive(Clone, Copy)]
enum Hit {
    Kick(f32),
    Clap(f32),
    Hat(f32),
    Open(f32),
    Crash(f32),
    /// A bass note, in Hz, loudness and length in beats.
    Sub(f32, f32, f32),
}

/// A bass or chord root for each bar of a four-bar phrase.
const ROOTS: [f32; 4] = [55.0, 55.0 * 1.2, 55.0 * 1.5, 55.0 * 1.35];

/// What is played.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    House,
    Techno,
    Dnb,
    DnbHalf,
    HipHop,
    /// Kicks on one, three and three's "and", snares on two and four, a bass
    /// note on every beat.
    Rock,
    /// A soft kick and another bass note on every beat, swung hats.
    Walking,
}

/// One track of the corpus.
#[derive(Clone)]
struct Spec {
    name: &'static str,
    style: Style,
    tempo: Tempo,
    seconds: f64,
    /// Beats in the bar the estimate is scored against: 4, or 8 for drum
    /// and bass, whose half-time reading (87 BPM) has a bar of four of its
    /// own beats.
    bar_beats: usize,
    /// The first beat's place in its bar, 0 to 3.
    start_in_bar: usize,
    /// Seconds before the first beat.
    lead_in: f64,
    /// 1 for the usual bar-start cues (a bass note and a chord on "one"),
    /// 0 for none: a bar nothing marks.
    accent: f32,
    /// Bars, from the first whole one, with no kick and no clap.
    breakdown: Option<(usize, usize)>,
    /// How far a sustained pad ducks under every kick, 0 to 1.
    duck: f32,
    /// A reverb's decay time in seconds and its wet level.
    reverb: Option<(f32, f32)>,
    /// A hiss at this level under the music, in dB.
    noise_db: Option<f32>,
    /// The voices: a multiplier on the bass and chord roots (the key), the
    /// kick's pitch in Hz and decay in seconds, and the noise seed (hats,
    /// claps, the room). The held-out tracks differ from the tuned ones in
    /// these (P-27).
    key: f32,
    kick_hz: f32,
    kick_tau: f32,
    seed: u32,
}

impl Spec {
    fn new(name: &'static str, style: Style, tempo: Tempo, seconds: f64) -> Self {
        Self {
            name,
            style,
            tempo,
            seconds,
            bar_beats: 4,
            start_in_bar: 0,
            lead_in: 0.2,
            accent: 1.0,
            breakdown: None,
            duck: 0.0,
            reverb: None,
            noise_db: None,
            key: 1.0,
            kick_hz: 55.0,
            kick_tau: 0.08,
            seed: 0x9E37_79B9,
        }
    }
}

/// A bar the break covers (no kick, no clap), or the drop's first bar.
fn in_break(spec: &Spec, bar: usize) -> bool {
    spec.breakdown
        .is_some_and(|(from, to)| (from..to).contains(&bar))
}

/// The hits on beat `beat` (counted from the start): beat-fractions and
/// what is played. `bar` and `slot` are its place in the music's bars.
fn hits_on(spec: &Spec, bar: usize, slot: usize) -> Vec<(f64, Hit)> {
    let root = spec.key * ROOTS.get(bar % 4).copied().unwrap_or(55.0);
    let brk = in_break(spec, bar);
    let drop = spec.breakdown.is_some_and(|(_, to)| bar == to) && slot == 0;
    let acc = spec.accent;
    let mut out: Vec<(f64, Hit)> = Vec::new();
    match spec.style {
        Style::House => {
            if !brk {
                out.push((0.0, Hit::Kick(0.9)));
                if slot % 2 == 1 {
                    out.push((0.0, Hit::Clap(0.4)));
                }
                out.push((0.5, Hit::Sub(root, 0.3, 0.4)));
                out.push((0.5, Hit::Open(0.25)));
            } else {
                out.push((0.5, Hit::Hat(0.14)));
                out.push((0.0, Hit::Hat(0.08)));
            }
            if slot == 0 && acc > 0.0 && !brk {
                out.push((0.0, Hit::Sub(root, 0.5 * acc, 1.0)));
            }
            if drop {
                out.push((0.0, Hit::Crash(0.5)));
            }
        }
        Style::Techno => {
            out.push((0.0, Hit::Kick(0.9)));
            out.push((0.5, Hit::Open(0.25)));
            out.push((0.25, Hit::Hat(0.1)));
            out.push((0.75, Hit::Hat(0.1)));
            if slot % 2 == 1 {
                out.push((0.0, Hit::Clap(0.25)));
            }
            out.push((0.5, Hit::Sub(root, 0.25, 0.4)));
            if slot == 0 && acc > 0.0 {
                out.push((0.0, Hit::Sub(root, 0.3 * acc, 0.5)));
                if bar.is_multiple_of(4) {
                    out.push((0.0, Hit::Crash(0.2 * acc)));
                }
            }
        }
        Style::Dnb => {
            match slot {
                0 => out.push((0.0, Hit::Kick(0.9))),
                2 => out.push((0.5, Hit::Kick(0.8))),
                1 | 3 => out.push((0.0, Hit::Clap(0.5))),
                _ => {}
            }
            out.push((0.0, Hit::Hat(0.12)));
            out.push((0.5, Hit::Hat(0.12)));
            if slot == 0 || slot == 2 {
                out.push((if slot == 0 { 0.0 } else { 0.5 }, Hit::Sub(root, 0.4, 0.8)));
            }
            if slot == 0 && bar.is_multiple_of(2) && acc > 0.0 {
                out.push((0.0, Hit::Sub(root, 0.4 * acc, 2.0)));
            }
        }
        Style::DnbHalf => {
            match slot {
                0 => out.push((0.0, Hit::Kick(0.9))),
                1 => out.push((0.75, Hit::Kick(0.7))),
                2 => out.push((0.0, Hit::Clap(0.55))),
                _ => {}
            }
            out.push((0.0, Hit::Hat(0.12)));
            out.push((0.5, Hit::Hat(0.12)));
            if slot == 0 {
                out.push((0.0, Hit::Sub(root, 0.45, 1.5)));
                if bar.is_multiple_of(2) && acc > 0.0 {
                    out.push((0.0, Hit::Sub(root, 0.4 * acc, 2.0)));
                }
            }
        }
        Style::Rock => {
            match slot {
                0 => out.push((0.0, Hit::Kick(0.8))),
                2 => {
                    out.push((0.0, Hit::Kick(0.75)));
                    out.push((0.5, Hit::Kick(0.7)));
                }
                _ => out.push((0.0, Hit::Clap(0.6))),
            }
            out.push((0.0, Hit::Hat(0.15)));
            out.push((0.5, Hit::Hat(0.12)));
            let level = if slot.is_multiple_of(2) { 0.4 } else { 0.3 };
            out.push((0.0, Hit::Sub(root, level, 0.5)));
        }
        Style::Walking => {
            let step = [1.0, 1.26, 1.5, 1.68].get(slot).copied().unwrap_or(1.0);
            out.push((0.0, Hit::Kick(0.25)));
            out.push((0.0, Hit::Sub(root * step, 0.45, 0.9)));
            out.push((0.0, Hit::Hat(0.2)));
            if slot % 2 == 1 {
                out.push((0.0, Hit::Hat(0.3)));
                out.push((0.667, Hit::Hat(0.2)));
            }
            if slot == 2 && bar % 2 == 1 {
                out.push((0.667, Hit::Kick(0.6)));
            }
        }
        Style::HipHop => {
            match slot {
                0 => out.push((0.0, Hit::Kick(0.9))),
                1 => {
                    out.push((0.0, Hit::Clap(0.5)));
                    out.push((0.5, Hit::Kick(0.7)));
                }
                2 => out.push((0.5, Hit::Kick(0.75))),
                _ => out.push((0.0, Hit::Clap(0.5))),
            }
            out.push((0.0, Hit::Hat(0.15)));
            out.push((0.58, Hit::Hat(0.1)));
            if slot == 0 {
                out.push((0.0, Hit::Sub(root, 0.4, 0.9)));
                if acc > 0.0 {
                    out.push((0.0, Hit::Sub(root, 0.3 * acc, 3.0)));
                }
            }
        }
    }
    out
}

/// Adds `hit` into `mix` from sample `start`.
fn add(mix: &mut [f32], start: usize, hit: &[f32]) {
    for (slot, value) in mix.iter_mut().skip(start).zip(hit) {
        *slot += value;
    }
}

/// A generated track and what is true of it.
struct Track {
    samples: Vec<f32>,
    /// Every beat in seconds.
    beats: Vec<f64>,
    /// The bar starts in seconds, by the reading the case is scored by
    /// (eight beats for drum and bass, which is read at half time).
    bars: Vec<f64>,
    /// The bar starts of four true beats.
    bars4: Vec<f64>,
    tempo: Tempo,
    /// Seconds of the first beat.
    lead_in: f64,
    /// True breakdown and drop times, when there are any.
    structure: Option<(f64, f64)>,
}

/// Renders `spec`.
fn render(spec: &Spec) -> Track {
    let total = (spec.seconds * f64::from(RATE)) as usize;
    let mut noise = Noise(spec.seed);
    let mut main = vec![0.0_f32; total];
    let mut pad = vec![0.0_f32; total];
    let mut kicks_at: Vec<f64> = Vec::new();
    let mut beats = Vec::new();
    let mut bars = Vec::new();
    let mut bars4 = Vec::new();
    let mut structure = None;

    let at = |seconds: f64| (seconds * f64::from(RATE)).round() as usize;
    let kick_wave = kick(1.0, spec.kick_hz, spec.kick_tau);
    let mut n = 0_usize;
    loop {
        let start = spec.tempo.time_of(n as f64) + spec.lead_in;
        if start >= spec.seconds - 0.5 {
            break;
        }
        let slot = (n + spec.start_in_bar) % 4;
        let bar = (n + spec.start_in_bar) / 4;
        beats.push(start);
        if (n + spec.start_in_bar).is_multiple_of(spec.bar_beats) {
            bars.push(start);
        }
        if slot == 0 {
            bars4.push(start);
        }
        if let Some((from, to)) = spec.breakdown {
            if bar == from && slot == 0 {
                structure = Some((start, structure.map_or(0.0, |(_, drop)| drop)));
            }
            if bar == to && slot == 0 {
                structure = Some((structure.map_or(0.0, |(brk, _)| brk), start));
            }
        }
        let next = spec.tempo.time_of(n as f64 + 1.0) + spec.lead_in;
        let beat_len = (next - start) as f32;
        let root = spec.key * ROOTS.get(bar % 4).copied().unwrap_or(55.0);
        for (fraction, hit) in hits_on(spec, bar, slot) {
            let when = start + fraction * f64::from(beat_len);
            let begin = at(when);
            match hit {
                Hit::Kick(amp) => {
                    let wave: Vec<f32> = kick_wave.iter().map(|v| v * amp).collect();
                    add(&mut main, begin, &wave);
                    kicks_at.push(when);
                }
                Hit::Clap(amp) => add(&mut main, begin, &clap(&mut noise, amp)),
                Hit::Hat(amp) => add(&mut main, begin, &hiss(&mut noise, amp, 0.02, 0.1)),
                Hit::Open(amp) => add(&mut main, begin, &hiss(&mut noise, amp, 0.12, 0.5)),
                Hit::Crash(amp) => add(&mut main, begin, &hiss(&mut noise, amp, 0.6, 1.8)),
                Hit::Sub(freq, amp, beats_long) => {
                    let seconds = beats_long * beat_len;
                    add(
                        &mut main,
                        begin,
                        &voice(&[freq], amp, seconds, seconds * 0.7),
                    );
                }
            }
        }
        // The pad: a chord a bar long, from the bar's first beat (or, with
        // no accent, one note held through).
        if slot == 0 && (spec.accent > 0.0 || n == 0) {
            let chord = [root * 4.0, root * 4.0 * 1.26, root * 4.0 * 1.5];
            let long = 4.0 * beat_len;
            let level = if in_break(spec, bar) { 0.3 } else { 0.18 };
            let level = if spec.duck > 0.0 { 0.5 } else { level };
            let level = if spec.accent > 0.0 { level } else { 0.0 };
            add(
                &mut pad,
                begin_of(start, &at),
                &voice(&chord, level, long, f32::INFINITY),
            );
        }
        n += 1;
    }

    // The pad ducks under the kick, as a sidechain compressor does.
    if spec.duck > 0.0 {
        let mut next_kick = 0;
        let mut last: Option<f64> = None;
        for (i, slot) in pad.iter_mut().enumerate() {
            let t = i as f64 / f64::from(RATE);
            while kicks_at.get(next_kick).is_some_and(|&k| k <= t) {
                last = kicks_at.get(next_kick).copied();
                next_kick += 1;
            }
            if let Some(k) = last {
                *slot *= 1.0 - spec.duck * (-((t - k) as f32) / 0.18).exp();
            }
        }
    }
    for (slot, value) in main.iter_mut().zip(&pad) {
        *slot += value;
    }

    if let Some((decay, wet)) = spec.reverb {
        main = reverb(&main, decay, wet);
    }
    let peak = main.iter().fold(0.0_f32, |m, v| m.max(v.abs())).max(1e-6);
    for value in &mut main {
        *value *= 0.8 / peak;
    }
    if let Some(db) = spec.noise_db {
        let power = main.iter().map(|v| v * v).sum::<f32>() / main.len().max(1) as f32;
        let gain = power.sqrt() * 10.0_f32.powf(db / 20.0);
        // A room's hiss is mostly low: a one-pole low-pass of white noise.
        let mut low = 0.0_f32;
        for value in &mut main {
            low += (noise.next() - low) * 0.3;
            *value += gain * low * 2.0;
        }
    }
    Track {
        samples: main,
        beats,
        bars,
        bars4,
        tempo: spec.tempo,
        lead_in: spec.lead_in,
        structure,
    }
}

/// The sample a time falls on.
fn begin_of(seconds: f64, at: &impl Fn(f64) -> usize) -> usize {
    at(seconds)
}

/// A Schroeder reverb: four combs and two all-passes, added to the dry.
fn reverb(dry: &[f32], decay: f32, wet: f32) -> Vec<f32> {
    let scale = RATE as f32 / 44_100.0;
    let combs: Vec<usize> = [1557, 1617, 1491, 1422]
        .iter()
        .map(|d| (*d as f32 * scale) as usize)
        .collect();
    let mut sum = vec![0.0_f32; dry.len()];
    for delay in combs {
        let gain = 10.0_f32.powf(-3.0 * delay as f32 / (decay * RATE as f32));
        let mut line = vec![0.0_f32; delay];
        for (i, &x) in dry.iter().enumerate() {
            let slot = i % delay;
            let echoed = line.get(slot).copied().unwrap_or(0.0);
            let y = x + gain * echoed;
            if let Some(cell) = line.get_mut(slot) {
                *cell = y;
            }
            if let Some(out) = sum.get_mut(i) {
                *out += y * 0.25;
            }
        }
    }
    for delay in [225_usize, 556] {
        let delay = (delay as f32 * scale) as usize;
        let mut line = vec![0.0_f32; delay];
        for (i, value) in sum.iter_mut().enumerate() {
            let slot = i % delay;
            let held = line.get(slot).copied().unwrap_or(0.0);
            let x = *value;
            let y = held - 0.5 * x;
            if let Some(cell) = line.get_mut(slot) {
                *cell = x + 0.5 * held;
            }
            *value = y;
        }
    }
    dry.iter()
        .zip(&sum)
        .map(|(d, w)| d + wet * 3.0 * w)
        .collect()
}

// ---------------------------------------------------------------------------
// Running the detectors.
// ---------------------------------------------------------------------------

/// One analysed frame, as the playlist clock's input sees it.
struct Row {
    time: f64,
    /// The beat grid's position (`AudioFrame::grid_beats`).
    beats: f64,
    /// The frame's downbeat offset and confidence.
    offset: f32,
    confidence: f32,
}

/// Everything the detectors said about a track.
struct Run {
    /// When `syn_BeatTime` stepped (the detected bass hits).
    counter: Vec<f64>,
    frames: Vec<Row>,
    /// (time, published BPM) per frame.
    tempo: Vec<(f64, f32)>,
    events: Vec<(f64, Event)>,
}

fn scalar(frame: &AudioFrame, name: &str) -> f32 {
    frame.scalar(name).unwrap_or(0.0)
}

/// The position the playlist clock counts beats on (D1128).
fn clock_beats(frame: &AudioFrame) -> f64 {
    frame.grid_beats
}

/// Pushes a track through the analyser and the event detector, with a tempo
/// reading chosen (P-25).
fn listen_with(track: &Track, reading: TempoReading) -> Run {
    listen_at(track, reading, FPS)
}

/// The same with the analyser called `fps` times a second. The app's capture
/// thread calls it every 10 ms and a little, not at the display's rate.
fn listen_at(track: &Track, reading: TempoReading, fps: f32) -> Run {
    let mut analyzer = Analyzer::new(RATE);
    // The tracks are recordings, with no room round them (D1227).
    analyzer.set_microphone(false);
    analyzer.set_tempo_reading(reading);
    let mut detector = EventDetector::default();
    let mut run = Run {
        counter: Vec::new(),
        frames: Vec::new(),
        tempo: Vec::new(),
        events: Vec::new(),
    };
    let mut last = 0_i64;
    offline::run(&mut analyzer, &track.samples, fps, |time, frame| {
        let time = f64::from(time);
        let counter = scalar(frame, "syn_BeatTime") as i64;
        for _ in last..counter {
            run.counter.push(time);
        }
        last = counter;
        run.frames.push(Row {
            time,
            beats: clock_beats(frame),
            offset: frame.downbeat[0],
            confidence: frame.downbeat[1],
        });
        run.tempo.push((time, scalar(frame, "syn_BPM")));
        let [whole, bass] = frame.energy;
        if let Some(event) = detector.step(1.0 / fps, whole, bass, frame.pulse) {
            run.events.push((time, event));
        }
    });
    run
}

/// The bar starts the playlist clock would see: each frame at which
/// `floor((beats - downbeat) / 4)` rose, with the downbeat taken as the app's
/// `BeatReader` takes it (the estimate at confidence 0.5 or more, else 0),
/// and whether the estimate was confident then.
fn bar_starts(run: &Run) -> Vec<(f64, bool)> {
    let mut starts = Vec::new();
    let mut last: Option<i64> = None;
    for row in &run.frames {
        let sure = row.confidence >= DOWNBEAT_CONFIDENCE;
        let offset = if sure {
            f64::from(row.offset.round())
        } else {
            0.0
        };
        let bar = ((row.beats - offset) / 4.0).floor() as i64;
        if last.is_some_and(|before| bar > before) {
            starts.push((row.time, sure));
        }
        last = Some(bar);
    }
    starts
}

// ---------------------------------------------------------------------------
// Scoring.
// ---------------------------------------------------------------------------

/// How a window of a run scored.
#[derive(Clone, Debug, Default)]
struct Score {
    /// Beat F-measure of the counter (the detected bass hits) in the window.
    f: f64,
    /// The same for the beat grid's whole beats, which the clock counts.
    grid_f: f64,
    /// Median of the clock grid's whole beats minus the true beat, ms: the
    /// lag the clock hears the beat with (P-27).
    grid_lag_ms: f64,
    /// Median detected minus true beat time of the counter, ms.
    bias_ms: f64,
    /// Median tempo error, share of the true tempo.
    tempo_err: f64,
    /// The same with a half or double tempo forgiven.
    tempo_err_octave: f64,
    /// Bar-start F-measure at the clock's input, against the bars the case
    /// is scored by (eight beats for drum and bass, read at half time).
    bar_f: f64,
    /// The same against bars of four true beats.
    bar_f4: f64,
    /// Share of frames in the window with a confident bar estimate.
    confident: f64,
    /// Of the bar starts seen while confident, the share on a true one.
    bars_confident: f64,
    /// The furthest the grid stepped back in the window, in beats.
    back: f64,
    /// Seconds from the window's start to eight matched beats in a row.
    beat_lock: Option<f64>,
    /// Seconds from the window's start to three true bars in a row found.
    bar_lock: Option<f64>,
    /// Detected counter steps in the window.
    detected: usize,
    /// True beats in the window.
    truth: usize,
}

/// For each of `found`, the index of the unused `truth` time nearest it
/// within the window, if any.
fn match_times(truth: &[f64], found: &[f64]) -> Vec<Option<usize>> {
    let mut used = vec![false; truth.len()];
    found
        .iter()
        .map(|&t| {
            let nearest = truth
                .iter()
                .enumerate()
                .filter(|&(i, w)| !used.get(i).copied().unwrap_or(true) && (w - t).abs() <= WINDOW)
                .min_by(|a, b| (a.1 - t).abs().total_cmp(&(b.1 - t).abs()))
                .map(|(i, _)| i);
            if let Some(flag) = nearest.and_then(|i| used.get_mut(i)) {
                *flag = true;
            }
            nearest
        })
        .collect()
}

/// F-measure of `found` against `truth`, both within a window.
fn f_measure(truth: &[f64], found: &[f64]) -> f64 {
    if truth.len() + found.len() == 0 {
        return 0.0;
    }
    let tp = match_times(truth, found).iter().flatten().count();
    2.0 * tp as f64 / (truth.len() + found.len()) as f64
}

fn median(mut values: Vec<f64>) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

/// The first of `times` from `lo` that starts `run_len` found ones in a row,
/// as seconds from `lo`. A time is found when a detection in `found` lies
/// within the window of it.
fn lock_time(times: &[f64], found: &[f64], lo: f64, run_len: usize) -> Option<f64> {
    let hit: Vec<bool> = match_times(found, times)
        .iter()
        .map(Option::is_some)
        .collect();
    let first = times.iter().position(|t| *t >= lo.max(0.0))?;
    (first..times.len()).find_map(|start| {
        let window = hit.get(start..start + run_len)?;
        window
            .iter()
            .all(|h| *h)
            .then(|| times.get(start).map(|t| t - lo))
            .flatten()
    })
}

/// Scores `run` over `lo..hi` seconds.
fn score(track: &Track, run: &Run, lo: f64, hi: f64) -> Score {
    // Locks count from the window's start; everything else skips the
    // settling seconds, which a window from zero would otherwise score.
    let from = lo.max(SETTLE);
    let in_window = |t: f64| (from..hi).contains(&t);
    let times = |list: &[f64]| {
        list.iter()
            .copied()
            .filter(|t| in_window(*t))
            .collect::<Vec<_>>()
    };

    let truth = times(&track.beats);
    let counter = times(&run.counter);
    let f = f_measure(&truth, &counter);
    let bias_ms = median(
        match_times(&truth, &counter)
            .iter()
            .zip(&counter)
            .filter_map(|(m, c)| m.and_then(|i| truth.get(i)).map(|t| (c - t) * 1000.0))
            .collect(),
    );

    // The grid's whole beats.
    let mut grid = Vec::new();
    for pair in run.frames.windows(2) {
        if let [before, now] = pair
            && now.beats.floor() > before.beats.floor()
        {
            grid.push(now.time);
        }
    }
    let grid_in = times(&grid);
    let grid_f = f_measure(&truth, &grid_in);
    let grid_lag_ms = median(
        match_times(&truth, &grid_in)
            .iter()
            .zip(&grid_in)
            .filter_map(|(m, g)| m.and_then(|i| truth.get(i)).map(|t| (g - t) * 1000.0))
            .collect(),
    );
    let back = run
        .frames
        .windows(2)
        .filter(|pair| pair.get(1).is_some_and(|row| in_window(row.time)))
        .filter_map(|pair| Some(pair.first()?.beats - pair.get(1)?.beats))
        .fold(0.0_f64, f64::max);

    // Bars at the clock's input.
    let starts = bar_starts(run);
    let found: Vec<f64> = starts.iter().map(|(t, _)| *t).collect();
    // The bar starts are scored from the first confident frame of the
    // window (the learning of the bar line is the "bar-lock" column): the
    // switch from counting from zero to the estimate moves the bar number
    // once, and that is not a bar the clock gets wrong at the beat.
    let learned = run
        .frames
        .iter()
        .find(|r| in_window(r.time) && r.confidence >= DOWNBEAT_CONFIDENCE)
        .map_or(from, |r| r.time + 0.5);
    // A true bar a hair past the window's end still has its start inside it.
    let near = |list: &[f64]| {
        list.iter()
            .copied()
            .filter(|t| (learned..hi + WINDOW).contains(t))
            .collect::<Vec<_>>()
    };
    let bars = near(&track.bars);
    let bars4 = near(&track.bars4);
    let bar_f = f_measure(&bars, &near(&found));
    let bar_f4 = f_measure(&bars4, &near(&found));
    let sure: Vec<f64> = starts
        .iter()
        .filter(|(t, sure)| *sure && in_window(*t) && *t >= learned)
        .map(|(t, _)| *t)
        .collect();
    let right = match_times(&bars, &sure).iter().flatten().count();
    let frames_in = run.frames.iter().filter(|r| in_window(r.time)).count();
    let confident_frames = run
        .frames
        .iter()
        .filter(|r| in_window(r.time) && r.confidence >= DOWNBEAT_CONFIDENCE)
        .count();
    let share = |n: usize, of: usize| if of == 0 { 0.0 } else { n as f64 / of as f64 };

    // Tempo.
    let mut errors = Vec::new();
    let mut octave = Vec::new();
    for &(time, bpm) in &run.tempo {
        if !in_window(time) {
            continue;
        }
        let truth_bpm = track.tempo.bpm_at(time - track.lead_in);
        let bpm = f64::from(bpm);
        errors.push((bpm - truth_bpm).abs() / truth_bpm);
        octave.push(
            [1.0, 2.0, 0.5]
                .iter()
                .map(|m| (bpm - truth_bpm * m).abs() / (truth_bpm * m))
                .fold(f64::MAX, f64::min),
        );
    }

    let beat_lock = lock_time(&track.beats, &run.counter, lo, LOCK_RUN);
    let bar_lock = lock_time(&track.bars, &found, lo, BAR_LOCK_RUN);
    Score {
        f,
        grid_f,
        grid_lag_ms,
        bias_ms,
        tempo_err: median(errors),
        tempo_err_octave: median(octave),
        bar_f,
        bar_f4,
        confident: share(confident_frames, frames_in),
        // No confident bar start claims nothing, so nothing is wrong.
        bars_confident: if sure.is_empty() {
            1.0
        } else {
            share(right, sure.len())
        },
        back,
        beat_lock,
        bar_lock,
        detected: counter.len(),
        truth: truth.len(),
    }
}

// ---------------------------------------------------------------------------
// The corpus.
// ---------------------------------------------------------------------------

/// One case: a track, and the windows of it to score.
struct Case {
    spec: Spec,
    /// Named windows in seconds; the first covers the steady part.
    windows: Vec<(&'static str, f64, f64)>,
    /// What the event detector should report.
    expect: Expect,
}

/// The structure events a track should produce.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    /// None at all: the track has no breakdown to find.
    Neither,
    /// A breakdown, then a drop, once each.
    Both,
}

fn corpus() -> Vec<Case> {
    let steady = |spec: Spec| {
        let end = spec.seconds;
        Case {
            spec,
            windows: vec![("all", 0.0, end), ("late", 20.0, end)],
            expect: Expect::Neither,
        }
    };
    let house = |name, bpm| Spec::new(name, Style::House, Tempo::Steady(bpm), 60.0);
    let mut cases = vec![
        steady(house("house 120", 120.0)),
        steady(house("house 124", 124.0)),
        steady(house("house 128", 128.0)),
        steady(Spec::new(
            "techno 135",
            Style::Techno,
            Tempo::Steady(135.0),
            60.0,
        )),
        steady(Spec {
            bar_beats: 8,
            ..Spec::new("dnb 174", Style::Dnb, Tempo::Steady(174.0), 60.0)
        }),
        steady(Spec {
            bar_beats: 8,
            ..Spec::new(
                "dnb 174 half-time",
                Style::DnbHalf,
                Tempo::Steady(174.0),
                60.0,
            )
        }),
        steady(Spec::new(
            "hiphop 90 swing",
            Style::HipHop,
            Tempo::Steady(90.0),
            60.0,
        )),
        steady(Spec::new(
            "house ramp 120-128",
            Style::House,
            Tempo::Ramp(120.0, 128.0, 60.0),
            70.0,
        )),
        steady(Spec {
            start_in_bar: 2,
            lead_in: 0.13,
            ..house("house, starts mid-bar", 124.0)
        }),
        steady(Spec {
            duck: 0.9,
            ..house("house, sidechained pad", 124.0)
        }),
        steady(Spec {
            accent: 0.0,
            ..house("house, nothing marks one", 124.0)
        }),
        steady(Spec {
            accent: 0.4,
            ..house("house, soft bar cues", 124.0)
        }),
        steady(Spec {
            accent: 2.0,
            ..Spec::new(
                "techno, strong bar cues",
                Style::Techno,
                Tempo::Steady(135.0),
                60.0,
            )
        }),
    ];
    for (name, db) in [
        ("house 124 + noise 20 dB", 20.0),
        ("house 124 + noise 10 dB", 10.0),
        ("house 124 + noise 0 dB", 0.0),
    ] {
        cases.push(steady(Spec {
            noise_db: Some(-db),
            ..house(name, 124.0)
        }));
    }
    for (name, wet) in [
        ("house 124 + reverb 0.3", 0.3),
        ("house 124 + reverb 0.8", 0.8),
    ] {
        cases.push(steady(Spec {
            reverb: Some((1.6, wet)),
            ..house(name, 124.0)
        }));
    }
    cases.push(steady(Spec {
        reverb: Some((1.6, 0.5)),
        noise_db: Some(-10.0),
        ..Spec::new(
            "hiphop 90 + reverb + noise",
            Style::HipHop,
            Tempo::Steady(90.0),
            60.0,
        )
    }));
    // Held out (P-26): written, scored and committed before the change cue
    // was tuned, in other keys, with other kicks and other noise seeds, at
    // tempos none of the tuned tracks use. They are scored once after the
    // tuning, and both scores are in D1129.
    cases.push(steady(Spec {
        key: 1.33,
        kick_hz: 48.0,
        kick_tau: 0.1,
        seed: 0x1357_9BDF,
        start_in_bar: 1,
        ..Spec::new(
            "held-out techno 128 D",
            Style::Techno,
            Tempo::Steady(128.0),
            60.0,
        )
    }));
    cases.push(steady(Spec {
        key: 1.68,
        kick_hz: 62.0,
        kick_tau: 0.07,
        seed: 0x2468_ACE1,
        start_in_bar: 2,
        reverb: Some((1.2, 0.25)),
        ..Spec::new(
            "held-out techno 142 F#",
            Style::Techno,
            Tempo::Steady(142.0),
            60.0,
        )
    }));
    cases.push(steady(Spec {
        key: 0.8,
        kick_hz: 50.0,
        kick_tau: 0.09,
        seed: 0x0F0F_1234,
        start_in_bar: 3,
        ..Spec::new(
            "held-out techno 121 weak",
            Style::Techno,
            Tempo::Steady(121.0),
            60.0,
        )
    }));
    cases.push(steady(Spec {
        key: 1.12,
        kick_hz: 58.0,
        kick_tau: 0.075,
        seed: 0xBEEF_0042,
        start_in_bar: 2,
        ..Spec::new(
            "held-out house 118 low",
            Style::House,
            Tempo::Steady(118.0),
            60.0,
        )
    }));
    cases.push(steady(Spec {
        key: 1.25,
        kick_hz: 52.0,
        seed: 0x600D_F00D,
        start_in_bar: 1,
        ..Spec::new(
            "held-out hip hop 84",
            Style::HipHop,
            Tempo::Steady(84.0),
            60.0,
        )
    }));
    cases.push(steady(Spec {
        key: 0.9,
        kick_hz: 45.0,
        kick_tau: 0.11,
        seed: 0x7A7A_5151,
        start_in_bar: 2,
        noise_db: Some(-20.0),
        ..Spec::new(
            "held-out techno 134 noisy",
            Style::Techno,
            Tempo::Steady(134.0),
            60.0,
        )
    }));
    // Patterns whose heaviest beat is not one (D1155): unsure is the right
    // answer, and it was full confidence in the wrong bar.
    for (name, style, bpm) in [
        ("rock 112", Style::Rock, 112.0),
        ("rock 126", Style::Rock, 126.0),
        ("walking bass 131", Style::Walking, 131.0),
        ("walking bass 140", Style::Walking, 140.0),
    ] {
        cases.push(steady(Spec::new(name, style, Tempo::Steady(bpm), 60.0)));
    }
    // The tracks start at all four places in a bar, so bars counted from the
    // first beat (what an unsure estimate does) are not right by luck.
    for (i, case) in cases.iter_mut().enumerate() {
        if case.spec.start_in_bar == 0 {
            // A drum and bass track read at half tempo has beats only on
            // every second true beat, so it starts on an even one.
            let dnb = matches!(case.spec.style, Style::Dnb | Style::DnbHalf);
            case.spec.start_in_bar = if dnb { 2 } else { (i + 1) % 4 };
        }
    }
    // A break: kick-less bars from `from` to `to` of a 128 BPM house track
    // `bars` long, the track starting on the last beat of a bar. Windows: before it, inside it, and after the drop.
    let bar = 4.0 * 60.0 / 128.0;
    let mut breaks = |name: &'static str,
                      from: usize,
                      to: usize,
                      bars: usize,
                      expect: Expect,
                      tweak: &dyn Fn(Spec) -> Spec| {
        let start = 0.2 + (4 * from - 3) as f64 * bar / 4.0;
        let drop = 0.2 + (4 * to - 3) as f64 * bar / 4.0;
        let spec = tweak(Spec {
            start_in_bar: 3,
            breakdown: Some((from, to)),
            ..Spec::new(
                name,
                Style::House,
                Tempo::Steady(128.0),
                0.2 + bars as f64 * bar,
            )
        });
        cases.push(Case {
            spec,
            windows: vec![
                ("before", SETTLE, start),
                ("break", start, drop),
                (
                    "after drop",
                    drop,
                    (drop + 30.0).min(0.2 + bars as f64 * bar),
                ),
            ],
            expect,
        });
    };
    // Sixteen bars of kick, sixteen without, sixteen after.
    breaks("house 128 breakdown", 16, 32, 48, Expect::Both, &|s| s);
    breaks("breakdown + noise 10 dB", 16, 32, 48, Expect::Both, &|s| {
        Spec {
            noise_db: Some(-10.0),
            ..s
        }
    });
    breaks("breakdown + reverb 0.5", 16, 32, 48, Expect::Both, &|s| {
        Spec {
            reverb: Some((1.6, 0.5)),
            ..s
        }
    });
    // Four bars is a short break; one bar is a dropout, not structure.
    breaks("4-bar breakdown", 16, 20, 40, Expect::Both, &|s| s);
    breaks("1-bar dropout", 16, 17, 32, Expect::Neither, &|s| s);
    cases
}

/// One case's scored windows and events.
struct Outcome {
    name: &'static str,
    scores: Vec<(&'static str, Score)>,
    events: Vec<(f64, Event)>,
    structure: Option<(f64, f64)>,
    expect: Expect,
    bpm: f64,
}

fn run_case(case: &Case, fps: f32) -> Outcome {
    let track = render(&case.spec);
    let run = listen_at(&track, TempoReading::Auto, fps);
    if std::env::var("GT_DEBUG").is_ok_and(|n| n == case.spec.name) {
        let late = |l: &[f64]| {
            l.iter()
                .filter(|t| **t > 20.0)
                .take(30)
                .map(|t| format!("{t:.2}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        eprintln!("truth bars {}", late(&track.bars));
        eprintln!("truth beats {}", late(&track.beats));
        let found: Vec<f64> = bar_starts(&run).iter().map(|(t, _)| *t).collect();
        eprintln!("found bars {}", late(&found));
        let grid: Vec<f64> = run
            .frames
            .windows(2)
            .filter(|p| p[1].beats.floor() > p[0].beats.floor())
            .map(|p| p[1].time)
            .collect();
        eprintln!("grid beats {}", late(&grid));
        let sure: Vec<String> = bar_starts(&run)
            .iter()
            .filter(|(t, _)| *t > 5.0 && *t < 30.0)
            .map(|(t, c)| format!("{t:.2}{}", if *c { "*" } else { "" }))
            .collect();
        eprintln!("starts {}", sure.join(" "));
        eprintln!(
            "bars {}",
            track
                .bars
                .iter()
                .filter(|t| **t > 5.0 && **t < 30.0)
                .map(|t| format!("{t:.2}"))
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    Outcome {
        name: case.spec.name,
        scores: case
            .windows
            .iter()
            .map(|&(label, lo, hi)| (label, score(&track, &run, lo, hi)))
            .collect(),
        events: run.events.clone(),
        structure: track.structure,
        expect: case.expect,
        bpm: track.tempo.bpm_at(30.0),
    }
}

fn run_corpus(fps: f32) -> Result<Vec<Outcome>> {
    let cases = corpus();
    std::thread::scope(|scope| {
        let handles: Vec<_> = cases
            .iter()
            .map(|case| scope.spawn(move || run_case(case, fps)))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().map_err(|_| anyhow!("a case panicked")))
            .collect()
    })
}

/// A table of every case and window.
fn table(outcomes: &[Outcome]) -> String {
    let mut text = String::new();
    text.push_str(
        "case                          window      bpm   F70 gridF  lag bias  tempo oct% barF barF4 conf  b|c  back  lock bar-lock  det/true events\n",
    );
    let lock = |value: Option<f64>| value.map_or("   -".to_string(), |v| format!("{v:4.1}"));
    for outcome in outcomes {
        for (label, s) in &outcome.scores {
            text.push_str(&format!(
                "{:<29} {:<10} {:>4.0} {:>5.2} {:>5.2} {:>4.0} {:>5.0} {:>5.1} {:>4.1} {:>5.2} {:>5.2} {:>4.2} {:>4.2} {:>5.2} {} {}  {:>4}/{:<4} {}\n",
                outcome.name,
                label,
                outcome.bpm,
                s.f,
                s.grid_f,
                s.grid_lag_ms,
                s.bias_ms,
                s.tempo_err * 100.0,
                s.tempo_err_octave * 100.0,
                s.bar_f,
                s.bar_f4,
                s.confident,
                s.bars_confident,
                s.back,
                lock(s.beat_lock),
                lock(s.bar_lock),
                s.detected,
                s.truth,
                outcome
                    .events
                    .iter()
                    .map(|(t, e)| format!("{e:?}@{t:.1}"))
                    .collect::<Vec<_>>()
                    .join(" "),
            ));
        }
        if let Some((brk, drop)) = outcome.structure {
            text.push_str(&format!(
                "{:<29} true breakdown at {brk:.1} s, drop at {drop:.1} s\n",
                ""
            ));
        }
    }
    text
}

/// What a case must at least do. Bounds sit a little outside the numbers
/// measured when they were set (D1124), so a change that makes a case worse
/// fails and one that only moves a hit by a frame does not.
#[derive(Clone, Copy)]
struct Bound {
    case: &'static str,
    window: &'static str,
    /// The least beat F-measure of the counter the clock counts on.
    f: f64,
    /// The most median tempo error, an octave forgiven, as a share.
    tempo: f64,
    /// The least bar-start F-measure at the clock's input (D1128).
    bar_f: f64,
    /// The least share of frames with a confident bar estimate (and the
    /// most, for a track nothing marks the bars of).
    confident: f64,
    confident_most: f64,
    /// The least right bar starts among confident ones, wherever any were
    /// confident: unsure is allowed, confidently wrong is not.
    bars_confident: f64,
    /// The latest, in seconds from the window's start, that eight beats in
    /// a row, and eight right and confident bar starts in a row, are found.
    beat_lock: f64,
    bar_lock: f64,
    /// The furthest the clock's grid may step back in the window, in beats.
    back: f64,
    /// The most the median of the grid's whole beats may lead or lag the
    /// true beat, in ms (P-27).
    lag_ms: f64,
}

/// A bound that asks nothing until a field is set.
const ANY: Bound = Bound {
    case: "",
    window: "",
    f: 0.0,
    tempo: 1.0,
    bar_f: 0.0,
    confident: 0.0,
    confident_most: 1.0,
    bars_confident: 0.9,
    beat_lock: f64::MAX,
    bar_lock: f64::MAX,
    back: 1e-9,
    lag_ms: 25.0,
};

#[rustfmt::skip]
const BOUNDS: &[Bound] = &[
    // Four on the floor: beats, tempo and, with the usual cues, the bar
    // starts the clock sees. The "all" windows (from zero) hold the time to
    // lock.
    Bound { case: "house 120", window: "late", f: 0.95, tempo: 0.02, bar_f: 0.95, confident: 0.9, ..ANY },
    Bound { case: "house 120", window: "all", beat_lock: 5.0, bar_lock: 25.0, ..ANY },
    Bound { case: "house 124", window: "late", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, ..ANY },
    Bound { case: "house 124", window: "all", beat_lock: 5.0, bar_lock: 25.0, ..ANY },
    Bound { case: "house 128", window: "late", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, ..ANY },
    Bound { case: "house 128", window: "all", beat_lock: 5.0, bar_lock: 25.0, ..ANY },
    Bound { case: "house ramp 120-128", window: "late", f: 0.98, tempo: 0.02, bar_f: 0.97,  confident: 0.9, ..ANY },
    Bound { case: "house ramp 120-128", window: "all", beat_lock: 5.0, bar_lock: 25.0, ..ANY },
    Bound { case: "house, starts mid-bar", window: "late", f: 0.97, tempo: 0.01, bar_f: 0.98, confident: 0.9, ..ANY },
    Bound { case: "house, starts mid-bar", window: "all", beat_lock: 5.0, bar_lock: 25.0, ..ANY },
    Bound { case: "house, sidechained pad", window: "late", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, ..ANY },
    Bound { case: "techno, strong bar cues", window: "late", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, ..ANY },
    Bound { case: "techno, strong bar cues", window: "all", beat_lock: 5.0, bar_lock: 25.0, ..ANY },
    // Weak or no bar cues: the beats are right, and the bars are said to
    // be unsure rather than guessed.
    // Weak cues, on the finer profile (D1129): a stab and a bass note a third
    // as loud are enough for a confident bar line, and a right one.
    Bound { case: "techno 135", window: "late", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, ..ANY },
    // Held out (P-26), scored once after the tuning: other keys, kicks,
    // noise seeds and tempos.
    Bound { case: "held-out techno 128 D", window: "late", f: 0.98, tempo: 0.02, bar_f: 0.95, confident: 0.9, ..ANY },
    Bound { case: "held-out techno 142 F#", window: "late", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, ..ANY },
    Bound { case: "held-out techno 121 weak", window: "late", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, ..ANY },
    Bound { case: "held-out house 118 low", window: "late", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, ..ANY },
    Bound { case: "held-out hip hop 84", window: "late", f: 0.25, tempo: 0.02, bar_f: 0.98, confident: 0.75, ..ANY },
    Bound { case: "held-out techno 134 noisy", window: "late", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, ..ANY },
    Bound { case: "house, nothing marks one", window: "late", f: 0.98, tempo: 0.01, confident_most: 0.1, ..ANY },
    Bound { case: "house, soft bar cues", window: "late", f: 0.98, tempo: 0.01, ..ANY },
    // Noise and reverb.
    Bound { case: "house 124 + noise 20 dB", window: "late", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, ..ANY },
    Bound { case: "house 124 + noise 10 dB", window: "late", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, ..ANY },
    Bound { case: "house 124 + noise 0 dB", window: "late", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, ..ANY },
    Bound { case: "house 124 + reverb 0.3", window: "late", f: 0.98, tempo: 0.01, ..ANY },
    Bound { case: "house 124 + reverb 0.8", window: "late", f: 0.85, tempo: 0.01, ..ANY },
    // Drum and bass reads at half time, so its bars are eight true beats
    // (barF); barF4 in the table is the same starts against bars of four.
    // The octave is forgiven in the tempo.
    Bound { case: "dnb 174", window: "late", f: 0.3, tempo: 0.02, bar_f: 0.95, confident: 0.8, ..ANY },
    Bound { case: "dnb 174 half-time", window: "late", f: 0.6, tempo: 0.02, bar_f: 0.95, confident: 0.9, ..ANY },
    // Syncopated drums: the tempo is right, and the clock's grid is on the
    // beat (gridF in the table), so its bars are too (D1128). The counter
    // `syn_BeatTime` is left as it was, and is not (F column).
    Bound { case: "hiphop 90 swing", window: "late", f: 0.25, tempo: 0.02, bar_f: 0.94, confident: 0.85, ..ANY },
    Bound { case: "hiphop 90 + reverb + noise", window: "late", f: 0.25, tempo: 0.02, bar_f: 0.94, confident: 0.7, ..ANY },
    Bound { case: "rock 112", window: "all", confident_most: 0.1, ..ANY },
    Bound { case: "rock 126", window: "all", confident_most: 0.1, ..ANY },
    Bound { case: "walking bass 131", window: "all", confident_most: 0.1, ..ANY },
    Bound { case: "walking bass 140", window: "all", confident_most: 0.1, ..ANY },
    // Structure: the beats come back with the kick, and the bars with them.
    Bound { case: "house 128 breakdown", window: "before", f: 0.98, tempo: 0.01, ..ANY },
    Bound { case: "house 128 breakdown", window: "after drop", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, beat_lock: 2.0, bar_lock: 5.0, ..ANY },
    Bound { case: "breakdown + noise 10 dB", window: "after drop", f: 0.95, tempo: 0.01, bar_f: 0.45, confident: 0.35, beat_lock: 3.0, bar_lock: 25.0, ..ANY },
    Bound { case: "breakdown + reverb 0.5", window: "after drop", f: 0.85, tempo: 0.01, bar_f: 0.85, beat_lock: 2.5, ..ANY },
    Bound { case: "4-bar breakdown", window: "after drop", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, beat_lock: 2.0, bar_lock: 2.0, ..ANY },
    Bound { case: "1-bar dropout", window: "after drop", f: 0.98, tempo: 0.01, bar_f: 0.98, confident: 0.9, beat_lock: 2.0, bar_lock: 2.0, ..ANY },
];

fn find<'a>(outcomes: &'a [Outcome], name: &str, window: &str) -> Result<&'a Score> {
    outcomes
        .iter()
        .find(|o| o.name == name)
        .and_then(|o| o.scores.iter().find(|(w, _)| *w == window))
        .map(|(_, s)| s)
        .ok_or_else(|| anyhow!("no {name} / {window} in the corpus"))
}

#[test]
fn the_corpus_is_scored_against_its_ground_truth() -> Result<()> {
    hold_to_bounds(&run_corpus(FPS)?, &[])
}

/// The same bounds at the rate the app's capture thread calls the analyser
/// (D1155): the corpus was only ever heard at 60 calls a second.
///
/// Not "dnb 174": its kicks and snares pull the half-time grid to two phases
/// about equally, and which one wins turns on the call rate and on where the
/// track starts. Of ten rates and four starts, eight are right (P-27).
#[test]
fn the_corpus_holds_its_bounds_at_the_app_s_call_rate() -> Result<()> {
    hold_to_bounds(&run_corpus(95.0)?, &["dnb 174"])
}

/// Every case of `outcomes` against [`BOUNDS`], but the ones named in
/// `except`.
fn hold_to_bounds(outcomes: &[Outcome], except: &[&str]) -> Result<()> {
    eprintln!("{}", table(outcomes));
    for outcome in outcomes {
        let kinds: Vec<Event> = outcome.events.iter().map(|(_, e)| *e).collect();
        match (outcome.expect, outcome.structure) {
            (Expect::Neither, _) => ensure!(
                kinds.is_empty(),
                "{}: no structure to find, yet {:?}",
                outcome.name,
                outcome.events
            ),
            (Expect::Both, Some((breakdown, drop))) => {
                ensure!(
                    kinds == [Event::Breakdown, Event::Drop],
                    "{}: a breakdown then a drop, got {:?}",
                    outcome.name,
                    outcome.events
                );
                let heard = |kind: Event| {
                    outcome
                        .events
                        .iter()
                        .find(|(_, e)| *e == kind)
                        .map(|(t, _)| *t)
                };
                let late = heard(Event::Breakdown).map(|t| t - breakdown);
                ensure!(
                    late.is_some_and(|l| (0.0..=EVENT_LATE).contains(&l)),
                    "{}: the breakdown at {breakdown:.1} s was heard {late:?} s late",
                    outcome.name
                );
                let late = heard(Event::Drop).map(|t| t - drop);
                ensure!(
                    late.is_some_and(|l| (-0.5..=EVENT_LATE).contains(&l)),
                    "{}: the drop at {drop:.1} s was heard {late:?} s late",
                    outcome.name
                );
            }
            (Expect::Both, None) => {
                return Err(anyhow!(
                    "{}: expects events but has no structure",
                    outcome.name
                ));
            }
        }
    }
    for bound in BOUNDS.iter().filter(|b| !except.contains(&b.case)) {
        let s = find(outcomes, bound.case, bound.window)?;
        let name = format!("{} / {}", bound.case, bound.window);
        ensure!(
            s.f >= bound.f,
            "{name}: beat F {:.3} under {}",
            s.f,
            bound.f
        );
        ensure!(
            s.tempo_err_octave <= bound.tempo,
            "{name}: tempo error {:.3} over {}",
            s.tempo_err_octave,
            bound.tempo
        );
        ensure!(
            s.grid_lag_ms.abs() < bound.lag_ms,
            "{name}: the grid is {:.1} ms from the beat, over {}",
            s.grid_lag_ms,
            bound.lag_ms
        );
        ensure!(
            s.back <= bound.back,
            "{name}: the grid stepped back {:.2} beats, over {}",
            s.back,
            bound.back
        );
        ensure!(
            s.bar_f >= bound.bar_f,
            "{name}: bar F {:.3} under {}",
            s.bar_f,
            bound.bar_f
        );
        ensure!(
            s.confident >= bound.confident,
            "{name}: confident share {:.3} under {}",
            s.confident,
            bound.confident
        );
        ensure!(
            s.confident <= bound.confident_most,
            "{name}: confident share {:.3} over {}: nothing marks these bars",
            s.confident,
            bound.confident_most
        );
        ensure!(
            s.confident == 0.0 || s.bars_confident >= bound.bars_confident,
            "{name}: right bars among confident {:.3} under {}",
            s.bars_confident,
            bound.bars_confident
        );
        ensure!(
            bound.beat_lock == f64::MAX || s.beat_lock.is_some_and(|t| t <= bound.beat_lock),
            "{name}: beats locked at {:?} s, wanted by {}",
            s.beat_lock,
            bound.beat_lock
        );
        ensure!(
            bound.bar_lock == f64::MAX || s.bar_lock.is_some_and(|t| t <= bound.bar_lock),
            "{name}: bars locked at {:?} s, wanted by {}",
            s.bar_lock,
            bound.bar_lock
        );
    }
    Ok(())
}

/// The median published tempo of `run` from 20 s on.
fn late_bpm(run: &Run) -> f64 {
    median(
        run.tempo
            .iter()
            .filter(|(t, _)| *t >= 20.0)
            .map(|(_, bpm)| f64::from(*bpm))
            .collect(),
    )
}

/// The tempo reading (P-25, D1130): automatic is what it always was, and a
/// chosen octave holds on both drum and bass tracks at both readings.
#[test]
fn the_chosen_tempo_octave_holds_on_drum_and_bass() -> Result<()> {
    let cases = corpus();
    let mut report = String::from("tempo reading, median BPM from 20 s\n");
    let mut failures = Vec::new();
    for name in [
        "dnb 174",
        "dnb 174 half-time",
        "house 124",
        "hiphop 90 swing",
        "techno 135",
    ] {
        let case = cases
            .iter()
            .find(|c| c.spec.name == name)
            .ok_or_else(|| anyhow!("no case {name}"))?;
        let track = render(&case.spec);
        let truth = case.spec.tempo.bpm_at(30.0);
        let mut line = format!("{name:<20} true {truth:>5.0}");
        for reading in TempoReading::ALL {
            let bpm = late_bpm(&listen_with(&track, reading));
            line.push_str(&format!("  {:<7} {bpm:>6.1}", reading.key()));
            let dnb = name.starts_with("dnb");
            let (want, held) = match reading {
                TempoReading::Auto => (truth, !dnb || (bpm - truth / 2.0).abs() < 0.03 * truth),
                TempoReading::Faster => (truth, (bpm - truth).abs() < 0.03 * truth),
                TempoReading::Slower => (truth / 2.0, (bpm - truth / 2.0).abs() < 0.03 * truth),
            };
            // Drum and bass must hold the chosen octave; the others are
            // reported (a clear tempo stays where it is: not asked to move).
            let must = dnb || reading == TempoReading::Auto;
            if must && !held {
                failures.push(format!(
                    "{name} {}: {bpm:.1}, wanted {want:.1}",
                    reading.key()
                ));
            }
        }
        report.push_str(&line);
        report.push('\n');
    }
    eprintln!("{report}");
    ensure!(failures.is_empty(), "{}", failures.join("; "));
    Ok(())
}

/// Another track at another tempo: the bar line learned on the last one is
/// given up on when the tempo jumps, whatever rate the analyser is called at
/// (D1155). D1128 compared the tempo with the last call's, so at the app's
/// 95 calls a second no jump was large enough, and the old bar line was
/// reported with full confidence, in the wrong place, for 10 to 17 s.
fn the_bar_line_follows_a_jump(from: f64, to: f64) -> Result<()> {
    let mut report = String::new();
    let mut failures = Vec::new();
    let beats = 95.0;
    let at = 0.2 + beats * 60.0 / from;
    let track = render(&Spec {
        start_in_bar: 1,
        ..Spec::new(
            "step",
            Style::House,
            Tempo::Step(from, to, beats),
            at + 160.0 * 60.0 / to,
        )
    });
    for fps in [60.0, 95.0, 144.0] {
        let run = listen_at(&track, TempoReading::Auto, fps);
        let after: Vec<f64> = bar_starts(&run)
            .iter()
            .filter(|(t, sure)| {
                *sure && *t > at && *t < track.samples.len() as f64 / f64::from(RATE) - 1.0
            })
            .map(|(t, _)| *t)
            .collect();
        let right = match_times(&track.bars, &after).iter().flatten().count();
        let wrong = after.len() - right;
        report.push_str(&format!(
            "{from} to {to} at {fps} calls a second: {right} right, {wrong} wrong\n"
        ));
        // The tempo window needs a few seconds to hear the new track, and
        // until then the bars go wrong for two to four starts.
        if wrong > 4 || right < 25 {
            failures.push(format!(
                "{from} to {to} at {fps}: {right} right, {wrong} wrong"
            ));
        }
    }
    eprintln!("{report}");
    ensure!(failures.is_empty(), "{}", failures.join("; "));
    Ok(())
}

/// A test for each jump, so the runner spreads them over its cores: one test
/// held all six and took 97 s of CI's Linux run on its own (D1361).
macro_rules! tempo_jump_tests {
    ($($name:ident: $from:literal => $to:literal),+ $(,)?) => {
        $(
            #[test]
            fn $name() -> Result<()> {
                the_bar_line_follows_a_jump($from, $to)
            }
        )+
    };
}

tempo_jump_tests! {
    a_bar_line_is_not_kept_across_a_jump_from_124_to_130: 124.0 => 130.0,
    a_bar_line_is_not_kept_across_a_jump_from_120_to_140: 120.0 => 140.0,
    a_bar_line_is_not_kept_across_a_jump_from_100_to_174: 100.0 => 174.0,
    a_bar_line_is_not_kept_across_a_jump_from_87_to_174: 87.0 => 174.0,
    a_bar_line_is_not_kept_across_a_jump_from_128_to_100: 128.0 => 100.0,
    a_bar_line_is_not_kept_across_a_jump_from_165_to_82_5: 165.0 => 82.5,
}

/// An outside clock's bar is the bar (D1155): what the estimate had learned
/// of the music, in the grid's old numbering, does not move it.
#[test]
fn the_bar_an_outside_clock_names_is_not_overruled_by_the_estimate() -> Result<()> {
    let track = render(&Spec {
        start_in_bar: 1,
        ..Spec::new("told", Style::House, Tempo::Steady(124.0), 60.0)
    });
    let mut analyzer = Analyzer::new(RATE);
    // The tracks are recordings, with no room round them (D1227).
    analyzer.set_microphone(false);
    // Start is sent on the music's third beat, after the estimate has learned
    // its own bar line, and the clock is told of from then on.
    let start = track
        .bars
        .iter()
        .find(|t| **t > 30.0)
        .map(|t| t + 2.0 * 60.0 / 124.0)
        .ok_or_else(|| anyhow!("no bar after 30 s"))?;
    let mut learned = false;
    let mut worst = 0.0_f64;
    let mut frames = 0_usize;
    let mut sent = false;
    let per_frame = (f64::from(RATE) / f64::from(FPS)) as usize;
    for (n, chunk) in track.samples.chunks(per_frame).enumerate() {
        let now = (n + 1) as f64 / f64::from(FPS);
        analyzer.set_bpm(124.0);
        if now >= start {
            let beat = (now - start) * 124.0 / 60.0;
            if !sent {
                sent = true;
                analyzer.sync_beat_in_bar(beat);
            }
            analyzer.follow_beat_in_bar(beat.rem_euclid(4.0));
        }
        analyzer.push(chunk);
        let frame = analyzer.analyze(1.0 / FPS);
        let [offset, confidence] = frame.downbeat;
        if now < start {
            learned |= confidence >= DOWNBEAT_CONFIDENCE;
        } else if now > start + 0.5 {
            let offset = if confidence >= DOWNBEAT_CONFIDENCE {
                offset
            } else {
                0.0
            };
            let said = (now - start) * 124.0 / 60.0;
            let off = (frame.grid_beats - f64::from(offset) - said + 2.0).rem_euclid(4.0) - 2.0;
            worst = worst.max(off.abs());
            frames += 1;
        }
    }
    ensure!(learned, "the estimate had a bar line of its own first");
    ensure!(frames > 600, "only {frames} frames after Start");
    ensure!(
        worst < 0.1,
        "the bar is {worst:.2} beats from where the outside clock put it"
    );
    Ok(())
}

/// A MIDI Start names the bar at once and the clock's tempo two beats later;
/// what the grid ran short of in between is made up, not held (D1155).
#[test]
fn what_the_grid_lost_before_the_clocks_tempo_was_known_is_made_up() -> Result<()> {
    const BPM: f64 = 140.0;
    let track = render(&Spec::new("start", Style::House, Tempo::Steady(BPM), 30.0));
    let mut analyzer = Analyzer::new(RATE);
    // The tracks are recordings, with no room round them (D1227).
    analyzer.set_microphone(false);
    let per_frame = (f64::from(RATE) / f64::from(FPS)) as usize;
    let start = track.lead_in;
    let mut sent = false;
    let mut off = f64::MAX;
    for (n, chunk) in track.samples.chunks(per_frame).enumerate() {
        analyzer.push(chunk);
        let grid = analyzer.analyze(1.0 / FPS).grid_beats;
        let beat = ((n + 1) as f64 / f64::from(FPS) - start) * BPM / 60.0;
        if beat < 0.0 {
            continue;
        }
        off = (grid - beat + 2.0).rem_euclid(4.0) - 2.0;
        if !sent {
            sent = true;
            analyzer.sync_beat_in_bar(beat);
        }
        if beat >= 2.0 {
            analyzer.set_bpm(BPM as f32);
            analyzer.follow_beat_in_bar(beat.rem_euclid(4.0));
        }
    }
    ensure!(
        off.abs() < 0.1,
        "{off:.2} beats from the clock half a minute after Start"
    );
    Ok(())
}

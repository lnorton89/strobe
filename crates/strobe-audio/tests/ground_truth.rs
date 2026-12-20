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
use strobe_audio::{Analyzer, AudioFrame, offline};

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

/// Matched beats in a row that make a lock.
const LOCK_RUN: usize = 8;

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
}

impl Tempo {
    /// The time in seconds, from the first beat, of beat position `beat`.
    fn time_of(self, beat: f64) -> f64 {
        match self {
            Tempo::Steady(bpm) => beat * 60.0 / bpm,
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
fn kick(amp: f32) -> Vec<f32> {
    let rate = RATE as f32;
    (0..(0.4 * rate) as usize)
        .map(|n| {
            let t = n as f32 / rate;
            let phase =
                std::f32::consts::TAU * (55.0 * t + 12.0 * (1.0 - (-t * 40.0).exp()) / 40.0);
            amp * (-t / 0.08).exp() * phase.sin()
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
    let root = ROOTS.get(bar % 4).copied().unwrap_or(55.0);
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
    /// Every beat in seconds, and whether it starts a bar.
    beats: Vec<(f64, bool)>,
    tempo: Tempo,
    /// Seconds of the first beat.
    lead_in: f64,
    /// True breakdown and drop times, when there are any.
    structure: Option<(f64, f64)>,
}

/// Renders `spec`.
fn render(spec: &Spec) -> Track {
    let total = (spec.seconds * f64::from(RATE)) as usize;
    let mut noise = Noise(0x9E37_79B9);
    let mut main = vec![0.0_f32; total];
    let mut pad = vec![0.0_f32; total];
    let mut kicks_at: Vec<f64> = Vec::new();
    let mut beats = Vec::new();
    let mut structure = None;

    let at = |seconds: f64| (seconds * f64::from(RATE)).round() as usize;
    let kick_wave = kick(1.0);
    let mut n = 0_usize;
    loop {
        let start = spec.tempo.time_of(n as f64) + spec.lead_in;
        if start >= spec.seconds - 0.5 {
            break;
        }
        let slot = (n + spec.start_in_bar) % 4;
        let bar = (n + spec.start_in_bar) / 4;
        beats.push((
            start,
            (n + spec.start_in_bar).is_multiple_of(spec.bar_beats),
        ));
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
        let root = ROOTS.get(bar % 4).copied().unwrap_or(55.0);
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

/// A beat the counter stepped on.
struct Detected {
    time: f64,
    /// The counter after the step.
    counter: i64,
    /// The frame's downbeat offset and confidence.
    offset: f32,
    confidence: f32,
}

/// Everything the detectors said about a track.
struct Run {
    beats: Vec<Detected>,
    /// When the analyser's beat grid crossed a whole beat.
    grid: Vec<f64>,
    /// (time, published BPM, BPM confidence) per frame.
    tempo: Vec<(f64, f32, f32)>,
    events: Vec<(f64, Event)>,
}

fn scalar(frame: &AudioFrame, name: &str) -> f32 {
    frame.scalar(name).unwrap_or(0.0)
}

/// Pushes a track through the analyser and the event detector.
fn listen(track: &Track) -> Run {
    let mut analyzer = Analyzer::new(RATE);
    let mut detector = EventDetector::default();
    let mut run = Run {
        beats: Vec::new(),
        grid: Vec::new(),
        tempo: Vec::new(),
        events: Vec::new(),
    };
    let mut last = 0_i64;
    let mut grid_last = f32::NAN;
    offline::run(&mut analyzer, &track.samples, FPS, |time, frame| {
        let time = f64::from(time);
        let counter = scalar(frame, "syn_BeatTime") as i64;
        if counter > last {
            for step in last + 1..=counter {
                run.beats.push(Detected {
                    time,
                    counter: step,
                    offset: frame.downbeat[0],
                    confidence: frame.downbeat[1],
                });
            }
        }
        last = counter;
        let twitch = scalar(frame, "syn_BPMTwitcher").floor();
        if grid_last.is_finite() && twitch > grid_last {
            run.grid.push(time);
        }
        grid_last = twitch;
        run.tempo.push((
            time,
            scalar(frame, "syn_BPM"),
            scalar(frame, "syn_BPMConfidence"),
        ));
        let [whole, bass] = frame.energy;
        if let Some(event) = detector.step(1.0 / FPS, whole, bass) {
            run.events.push((time, event));
        }
    });
    run
}

// ---------------------------------------------------------------------------
// Scoring.
// ---------------------------------------------------------------------------

/// How a window of a run scored.
#[derive(Clone, Debug, Default)]
struct Score {
    /// Beat F-measure within the window, 0 to 1.
    f: f64,
    /// Median detected minus true beat time, ms.
    bias_ms: f64,
    /// Median tempo error, share of the true tempo.
    tempo_err: f64,
    /// The same with a half or double tempo forgiven.
    tempo_err_octave: f64,
    /// Matched true bar starts called bar starts, 0 to 1 (chance: 0.25).
    bars: f64,
    /// Matched beats whose bar estimate was confident, 0 to 1.
    confident: f64,
    /// The same if the estimate were believed at any confidence above zero.
    leader_bars: f64,
    /// The same among bar starts whose estimate was confident.
    bars_confident: f64,
    /// Beat F-measure of the beat grid (the phase oscillators scenes read)
    /// rather than the counter.
    grid_f: f64,
    /// Seconds from the window's start to eight matched beats in a row.
    beat_lock: Option<f64>,
    /// Seconds from the window's start to eight right, confident bars.
    bar_lock: Option<f64>,
    /// Detected beats in the window.
    detected: usize,
    /// True beats in the window.
    truth: usize,
}

/// A detected beat matched to a true one: (index into truth, detection).
fn matches<'a>(track: &Track, run: &'a Run) -> Vec<(usize, &'a Detected)> {
    let mut used = vec![false; track.beats.len()];
    let mut out = Vec::new();
    for detection in &run.beats {
        let target = detection.time;
        let nearest = track
            .beats
            .iter()
            .enumerate()
            .filter(|&(i, (t, _))| {
                !used.get(i).copied().unwrap_or(true) && (t - target).abs() <= WINDOW
            })
            .min_by(|a, b| (a.1.0 - target).abs().total_cmp(&(b.1.0 - target).abs()));
        if let Some((i, _)) = nearest {
            if let Some(flag) = used.get_mut(i) {
                *flag = true;
            }
            out.push((i, detection));
        }
    }
    out
}

fn median(mut values: Vec<f64>) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

/// Whether the app's reader would call this detected beat a bar start.
fn starts_bar(detection: &Detected) -> bool {
    starts_bar_from(detection, DOWNBEAT_CONFIDENCE)
}

/// Whether the estimate's leading slot, however unsure, calls this beat a
/// bar start: what the detector would say if it were believed whenever it
/// has said anything.
fn starts_bar_from(detection: &Detected, least: f32) -> bool {
    let offset = if detection.confidence >= least && detection.confidence > 0.0 {
        detection.offset.round() as i64
    } else {
        0
    };
    (detection.counter - offset).rem_euclid(4) == 0
}

/// Scores `run` over `lo..hi` seconds.
fn score(track: &Track, run: &Run, lo: f64, hi: f64) -> Score {
    let pairs = matches(track, run);
    // Locks count from the window's start; everything else skips the
    // settling seconds, which a window from zero would otherwise score.
    let from = lo.max(SETTLE);
    let in_window = |t: f64| (from..hi).contains(&t);
    let truth = track.beats.iter().filter(|(t, _)| in_window(*t)).count();
    let detected = run.beats.iter().filter(|d| in_window(d.time)).count();
    let kept: Vec<&(usize, &Detected)> = pairs
        .iter()
        .filter(|(i, _)| track.beats.get(*i).is_some_and(|(t, _)| in_window(*t)))
        .collect();
    let tp = kept.len();
    let f = if truth + detected == 0 {
        0.0
    } else {
        2.0 * tp as f64 / (truth + detected) as f64
    };
    let bias_ms = median(
        kept.iter()
            .filter_map(|(i, d)| track.beats.get(*i).map(|(t, _)| (d.time - t) * 1000.0))
            .collect(),
    );

    // Bars: of the matched true bar starts, how many were called bar
    // starts (by the app's reader), and of the confident ones.
    let mut downs = 0;
    let mut right = 0;
    let mut confident = 0;
    let mut confident_downs = 0;
    let mut right_confident = 0;
    let mut right_leader = 0;
    for (i, d) in &kept {
        let Some(&(_, is_bar)) = track.beats.get(*i) else {
            continue;
        };
        let sure = d.confidence >= DOWNBEAT_CONFIDENCE;
        confident += usize::from(sure);
        if is_bar {
            downs += 1;
            let ok = starts_bar(d);
            right += usize::from(ok);
            right_leader += usize::from(starts_bar_from(d, f32::MIN_POSITIVE));
            if sure {
                confident_downs += 1;
                right_confident += usize::from(ok);
            }
        }
    }
    let share = |n: usize, of: usize| if of == 0 { 0.0 } else { n as f64 / of as f64 };

    // The grid's beats against the truth, the same way.
    let truth_times: Vec<f64> = track
        .beats
        .iter()
        .map(|(t, _)| *t)
        .filter(|t| in_window(*t))
        .collect();
    let grid_times: Vec<f64> = run.grid.iter().copied().filter(|t| in_window(*t)).collect();
    let mut grid_used = vec![false; truth_times.len()];
    let mut grid_tp = 0;
    for g in &grid_times {
        let nearest = truth_times
            .iter()
            .enumerate()
            .filter(|&(i, t)| !grid_used.get(i).copied().unwrap_or(true) && (t - g).abs() <= WINDOW)
            .min_by(|a, b| (a.1 - g).abs().total_cmp(&(b.1 - g).abs()));
        if let Some((i, _)) = nearest {
            if let Some(flag) = grid_used.get_mut(i) {
                *flag = true;
            }
            grid_tp += 1;
        }
    }
    let grid_f = if truth_times.len() + grid_times.len() == 0 {
        0.0
    } else {
        2.0 * f64::from(grid_tp) / (truth_times.len() + grid_times.len()) as f64
    };

    // Tempo.
    let mut errors = Vec::new();
    let mut octave = Vec::new();
    for &(time, bpm, _) in &run.tempo {
        if !in_window(time) || time < SETTLE {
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

    // Locks, from the window's start: eight beats in a row.
    let matched: Vec<Option<&Detected>> = {
        let mut slots: Vec<Option<&Detected>> = vec![None; track.beats.len()];
        for (i, d) in &pairs {
            if let Some(slot) = slots.get_mut(*i) {
                *slot = Some(d);
            }
        }
        slots
    };
    let first = track
        .beats
        .iter()
        .position(|(t, _)| *t >= lo.max(0.0))
        .unwrap_or(track.beats.len());
    let beat_lock = (first..track.beats.len()).find_map(|start| {
        let run_of = matched.get(start..start + LOCK_RUN)?;
        run_of
            .iter()
            .all(Option::is_some)
            .then(|| track.beats.get(start).map(|(t, _)| t - lo))
            .flatten()
    });
    let bar_lock = (first..track.beats.len()).find_map(|start| {
        let beats = track.beats.get(start..start + LOCK_RUN)?;
        let run_of = matched.get(start..start + LOCK_RUN)?;
        beats
            .iter()
            .zip(run_of)
            .all(|((_, is_bar), d)| {
                d.is_some_and(|d| d.confidence >= DOWNBEAT_CONFIDENCE && starts_bar(d) == *is_bar)
            })
            .then(|| beats.first().map(|(t, _)| t - lo))
            .flatten()
    });
    Score {
        f,
        grid_f,
        bias_ms,
        tempo_err: median(errors),
        tempo_err_octave: median(octave),
        bars: share(right, downs),
        leader_bars: share(right_leader, downs),
        confident: share(confident, tp),
        bars_confident: share(right_confident, confident_downs),
        beat_lock,
        bar_lock,
        detected,
        truth,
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
    // A break: kick-less bars from `from` to `to` of a 128 BPM house track
    // `bars` long. Windows: before it, inside it, and after the drop.
    let bar = 4.0 * 60.0 / 128.0;
    let mut breaks = |name: &'static str,
                      from: usize,
                      to: usize,
                      bars: usize,
                      expect: Expect,
                      tweak: &dyn Fn(Spec) -> Spec| {
        let start = 0.2 + from as f64 * bar;
        let drop = 0.2 + to as f64 * bar;
        let spec = tweak(Spec {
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

fn run_case(case: &Case) -> Outcome {
    let track = render(&case.spec);
    let run = listen(&track);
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

fn run_corpus() -> Result<Vec<Outcome>> {
    let cases = corpus();
    std::thread::scope(|scope| {
        let handles: Vec<_> = cases
            .iter()
            .map(|case| scope.spawn(|| run_case(case)))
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
        "case                          window      bpm   F70 gridF bias  tempo oct%  bars lead conf  b|c  lock bar-lock  det/true events\n",
    );
    let lock = |value: Option<f64>| value.map_or("   -".to_string(), |v| format!("{v:4.1}"));
    for outcome in outcomes {
        for (label, s) in &outcome.scores {
            text.push_str(&format!(
                "{:<29} {:<10} {:>4.0} {:>5.2} {:>5.2} {:>5.0} {:>5.1} {:>4.1} {:>5.2} {:>4.2} {:>4.2} {:>4.2} {} {}  {:>4}/{:<4} {}\n",
                outcome.name,
                label,
                outcome.bpm,
                s.f,
                s.grid_f,
                s.bias_ms,
                s.tempo_err * 100.0,
                s.tempo_err_octave * 100.0,
                s.bars,
                s.leader_bars,
                s.confident,
                s.bars_confident,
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
    /// The least share of true bar starts the bar estimate was confident
    /// about (and the most, for a track nothing marks the bars of).
    confident: f64,
    confident_most: f64,
    /// The least right bar starts among confident ones, wherever any were
    /// confident: unsure is allowed, confidently wrong is not.
    bars_confident: f64,
    /// The latest, in seconds from the window's start, that eight beats in
    /// a row, and eight right and confident bar starts in a row, are found.
    beat_lock: f64,
    bar_lock: f64,
}

/// A bound that asks nothing until a field is set.
const ANY: Bound = Bound {
    case: "",
    window: "",
    f: 0.0,
    tempo: 1.0,
    confident: 0.0,
    confident_most: 1.0,
    bars_confident: 0.9,
    beat_lock: f64::MAX,
    bar_lock: f64::MAX,
};

#[rustfmt::skip]
const BOUNDS: &[Bound] = &[
    // Four on the floor: beats, tempo and, with the usual cues, bars. The
    // "all" windows (from zero) hold the time to lock.
    Bound { case: "house 120", window: "late", f: 0.95, tempo: 0.02, confident: 0.9, ..ANY },
    Bound { case: "house 120", window: "all", beat_lock: 5.0, bar_lock: 25.0, ..ANY },
    Bound { case: "house 124", window: "late", f: 0.98, tempo: 0.01, confident: 0.9, ..ANY },
    Bound { case: "house 124", window: "all", beat_lock: 5.0, bar_lock: 25.0, ..ANY },
    Bound { case: "house 128", window: "late", f: 0.98, tempo: 0.01, confident: 0.9, ..ANY },
    Bound { case: "house 128", window: "all", beat_lock: 5.0, bar_lock: 25.0, ..ANY },
    Bound { case: "house ramp 120-128", window: "late", f: 0.98, tempo: 0.02, confident: 0.9, ..ANY },
    Bound { case: "house ramp 120-128", window: "all", beat_lock: 5.0, bar_lock: 25.0, ..ANY },
    Bound { case: "house, starts mid-bar", window: "late", f: 0.97, tempo: 0.01, confident: 0.9, ..ANY },
    Bound { case: "house, starts mid-bar", window: "all", beat_lock: 5.0, bar_lock: 25.0, ..ANY },
    Bound { case: "house, sidechained pad", window: "late", f: 0.98, tempo: 0.01, confident: 0.9, ..ANY },
    Bound { case: "techno, strong bar cues", window: "late", f: 0.98, tempo: 0.01, confident: 0.9, ..ANY },
    Bound { case: "techno, strong bar cues", window: "all", beat_lock: 5.0, bar_lock: 25.0, ..ANY },
    // Weak or no bar cues: the beats are right, and the bars are said to
    // be unsure rather than guessed.
    Bound { case: "techno 135", window: "late", f: 0.98, tempo: 0.01, ..ANY },
    Bound { case: "house, nothing marks one", window: "late", f: 0.98, tempo: 0.01, confident_most: 0.1, ..ANY },
    Bound { case: "house, soft bar cues", window: "late", f: 0.98, tempo: 0.01, ..ANY },
    // Noise and reverb.
    Bound { case: "house 124 + noise 20 dB", window: "late", f: 0.98, tempo: 0.01, confident: 0.9, ..ANY },
    Bound { case: "house 124 + noise 10 dB", window: "late", f: 0.98, tempo: 0.01, confident: 0.9, ..ANY },
    Bound { case: "house 124 + noise 0 dB", window: "late", f: 0.98, tempo: 0.01, confident: 0.9, ..ANY },
    Bound { case: "house 124 + reverb 0.3", window: "late", f: 0.98, tempo: 0.01, ..ANY },
    Bound { case: "house 124 + reverb 0.8", window: "late", f: 0.85, tempo: 0.01, confident: 0.05, ..ANY },
    // Drum and bass reads at half time; the octave is forgiven in the
    // tempo, and the beat counter lands on half of the beats (or the
    // kicks), which is what a half-time reading is.
    Bound { case: "dnb 174", window: "late", f: 0.3, tempo: 0.02, confident: 0.8, ..ANY },
    Bound { case: "dnb 174 half-time", window: "late", f: 0.6, tempo: 0.02, confident: 0.9, ..ANY },
    // Syncopated drums: the tempo is right, the grid is right (see the
    // table's gridF), and the counter, which counts detected bass hits,
    // is not: a follow-up, held here at what it is.
    Bound { case: "hiphop 90 swing", window: "late", f: 0.25, tempo: 0.02, confident: 0.85, ..ANY },
    Bound { case: "hiphop 90 + reverb + noise", window: "late", f: 0.25, tempo: 0.02, confident: 0.8, ..ANY },
    // Structure: the beats come back with the kick, and the bars with them.
    Bound { case: "house 128 breakdown", window: "before", f: 0.98, tempo: 0.01, ..ANY },
    Bound { case: "house 128 breakdown", window: "after drop", f: 0.98, tempo: 0.01, confident: 0.9, beat_lock: 2.0, bar_lock: 2.0, ..ANY },
    Bound { case: "breakdown + noise 10 dB", window: "after drop", f: 0.95, tempo: 0.01, confident: 0.35, beat_lock: 3.0, bar_lock: 25.0, ..ANY },
    Bound { case: "breakdown + reverb 0.5", window: "after drop", f: 0.85, tempo: 0.01, confident: 0.9, beat_lock: 2.0, bar_lock: 5.0, ..ANY },
    Bound { case: "4-bar breakdown", window: "after drop", f: 0.98, tempo: 0.01, confident: 0.9, beat_lock: 2.0, bar_lock: 2.0, ..ANY },
    Bound { case: "1-bar dropout", window: "after drop", f: 0.98, tempo: 0.01, confident: 0.9, beat_lock: 2.0, bar_lock: 2.0, ..ANY },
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
    let outcomes = run_corpus()?;
    eprintln!("{}", table(&outcomes));
    for outcome in &outcomes {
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
    for bound in BOUNDS {
        let s = find(&outcomes, bound.case, bound.window)?;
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

// ============================================================================
// Module:       strobe_app::show::bar_cue_tests
// Description:  A bar cue on the real playlist clock, fed by the real
//               analyser's grid through tempo and phase changes, a break
//               and drop, a source switch, a tap and a hand seek.
//
// Dependencies: strobe-audio (Analyzer); strobe-io (MidiClock);
//               strobe-playlist (PlaylistClock);
//               super::beat (BeatReader)
// ============================================================================

//! Bar cues on the grid the clock counts on (backlog P-24, D1128).
//!
//! Cues of eight beats play back to back. Each end the clock makes must be on
//! a bar line of the grid it is given (the frame at which the bar number
//! rose), never before the cue's eight beats are up, and never skip a cue.
//! The music is a synthetic kick track with tempo, phase and break changes.

use anyhow::{Result, anyhow, ensure};
use strobe_audio::Analyzer;
use strobe_playlist::{
    ClockConfig, ClockEvent, Command, Cue, CueSettings, DurationSpec, LoopMode, Playlist,
    PlaylistClock, SceneRef, Section, Timeline, TimelineConfig, TransitionSpec,
};

use super::beat::BeatReader;

const RATE: u32 = 48_000;
const FPS: f32 = 60.0;

/// One stretch of the music.
#[derive(Clone, Copy)]
struct Part {
    seconds: f64,
    bpm: f64,
    /// Whether the kick plays (a break has only a quiet hiss).
    kick: bool,
    /// Where in a beat the first kick of the stretch falls, in beats.
    shift: f64,
}

fn kick(samples: &mut [f32], at: usize, amp: f32) {
    let length = (RATE as usize / 5).min(samples.len().saturating_sub(at));
    for i in 0..length {
        let t = i as f32 / RATE as f32;
        let phase =
            2.0 * std::f32::consts::PI * (50.0 * t + 90.0 / 40.0 * (1.0 - (-t * 40.0).exp()));
        if let Some(s) = samples.get_mut(at + i) {
            *s += amp * (-t * 14.0).exp() * phase.sin();
        }
    }
}

/// The track: kicks on every beat, louder on each fourth; a deterministic
/// hiss under everything.
fn music(parts: &[Part]) -> Vec<f32> {
    let total: f64 = parts.iter().map(|p| p.seconds).sum();
    let mut samples = vec![0.0_f32; (total * f64::from(RATE)) as usize];
    let mut noise = 0x1234_5678_u32;
    for s in &mut samples {
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        *s = (noise as f32 / u32::MAX as f32 - 0.5) * 0.01;
    }
    let mut start = 0.0;
    let mut beat = 0_u64;
    for part in parts {
        let spacing = 60.0 / part.bpm;
        let mut t = start + part.shift * spacing;
        while t < start + part.seconds {
            if part.kick {
                let amp = if beat.is_multiple_of(4) { 0.9 } else { 0.6 };
                kick(&mut samples, (t * f64::from(RATE)) as usize, amp);
            }
            beat += 1;
            t += spacing;
        }
        start += part.seconds;
    }
    samples
}

fn playlist(cues: usize) -> Playlist {
    let mut playlist = Playlist::new("bars");
    playlist.loop_mode = LoopMode::Stop;
    playlist.defaults.transition = Some(TransitionSpec::cut());
    let mut section = Section::new("s");
    for i in 0..cues {
        let mut cue = Cue::new(SceneRef::Library(format!("c{i}")));
        cue.settings = CueSettings {
            duration: Some(DurationSpec::Beats(8)),
            ..CueSettings::default()
        };
        section.cues.push(cue);
    }
    playlist.sections.push(section);
    playlist
}

/// Something done to the run at a time.
#[derive(Clone, Copy)]
enum Act {
    /// The analyser is tapped.
    Tap,
    /// The grid the clock reads jumps by this many beats (a source switch).
    Switch(f64),
    /// Hand seek: `Command::Extend` by this many seconds.
    Extend(f64),
    /// Hand seek: jump to a cue.
    Jump(usize),
}

/// One cue start the clock made.
struct Start {
    time: f64,
    index: usize,
    /// The bar number rose on this frame.
    on_bar_line: bool,
    /// The clock was locked to the beat (confident) on this frame.
    locked: bool,
    /// A command, not the clock, made it.
    by_hand: bool,
}

struct Report {
    starts: Vec<Start>,
    /// The furthest the grid the clock was given stepped back, in beats,
    /// outside the frames of a tap or a switch.
    back: f64,
}

fn play(parts: &[Part], acts: &[(f64, Act)]) -> Result<Report> {
    let samples = music(parts);
    let mut analyzer = Analyzer::new(RATE);
    let reader = BeatReader::new();
    let mut clock = PlaylistClock::new(
        Timeline::from_playlist(&playlist(40), &TimelineConfig::default()),
        ClockConfig::default(),
    );
    let per_frame = f64::from(RATE) / f64::from(FPS);
    let dt = 1.0 / f64::from(FPS);
    let mut report = Report {
        starts: Vec::new(),
        back: 0.0,
    };
    let mut consumed = 0_usize;
    let mut frame = 0_u64;
    let mut jump = 0.0_f64;
    let mut done = vec![false; acts.len()];
    let mut last_bar: Option<i64> = None;
    let mut last_beats: Option<f64> = None;
    while consumed < samples.len() {
        frame += 1;
        let now = frame as f64 * dt;
        let target = ((frame as f64 * per_frame).round() as usize).min(samples.len());
        analyzer.push(
            samples
                .get(consumed..target)
                .ok_or_else(|| anyhow!("slice"))?,
        );
        consumed = target;
        let mut hand = false;
        let mut disturbed = false;
        for (i, (at, act)) in acts.iter().enumerate() {
            if done.get(i).copied().unwrap_or(true) || now < *at {
                continue;
            }
            if let Some(flag) = done.get_mut(i) {
                *flag = true;
            }
            match act {
                Act::Tap => {
                    analyzer.tap(now);
                    disturbed = true;
                }
                Act::Switch(beats) => {
                    jump += beats;
                    disturbed = true;
                }
                Act::Extend(seconds) => {
                    clock.apply(Command::Extend(*seconds));
                }
                Act::Jump(index) => {
                    hand = clock.apply(Command::JumpTo(*index));
                }
            }
        }
        let latest = analyzer.analyze(dt as f32);
        let beat = {
            let mut beat = reader.read(&latest.scalars, latest.grid_beats, latest.downbeat);
            beat.beats += jump;
            beat
        };
        let bar = beat.bar();
        let on_bar_line = last_bar.is_some_and(|before| bar > before);
        if let Some(before) = last_beats
            && !disturbed
        {
            report.back = report.back.max(before - beat.beats);
        }
        last_bar = Some(bar);
        last_beats = Some(beat.beats);
        clock.tick(dt, &beat);
        for event in clock.drain_events() {
            if let ClockEvent::CueStarted { index, .. } = event {
                report.starts.push(Start {
                    time: now,
                    index,
                    on_bar_line,
                    locked: beat
                        .confident_bpm(ClockConfig::default().confidence_threshold)
                        .is_some(),
                    by_hand: hand,
                });
            }
        }
    }
    Ok(report)
}

/// What every scenario must hold: each cue starts once and in order, the
/// ones the clock ended on its own are at least eight beats long and end on
/// a bar line while it was locked, and the grid never ran back.
fn check(report: &Report, from: f64, name: &str) -> Result<()> {
    ensure!(
        report.starts.len() >= 8,
        "{name}: only {} cues started",
        report.starts.len()
    );
    for pair in report.starts.windows(2) {
        let [before, now] = pair else { continue };
        ensure!(
            now.by_hand || now.index == before.index + 1,
            "{name}: cue {} followed cue {} (skipped or repeated)",
            now.index,
            before.index
        );
    }
    let locked_ends = report
        .starts
        .iter()
        .filter(|s| !s.by_hand && s.locked && s.on_bar_line && s.time >= from)
        .count();
    ensure!(
        locked_ends >= 2,
        "{name}: only {locked_ends} ends on a bar line while locked after {from} s"
    );
    for pair in report.starts.windows(2) {
        let [before, now] = pair else { continue };
        if now.by_hand || now.time < from {
            continue;
        }
        // Eight beats at 200 BPM, the fastest here, is 2.4 s.
        ensure!(
            now.time - before.time >= 2.3,
            "{name}: cue {} lasted {:.2} s, ended early",
            before.index,
            now.time - before.time
        );
        ensure!(
            now.on_bar_line || !now.locked,
            "{name}: cue {} ended at {:.2} s off a bar line while locked",
            before.index,
            now.time
        );
    }
    ensure!(
        report.back < 1e-9,
        "{name}: the grid stepped back {} beats",
        report.back
    );
    Ok(())
}

const fn steady(seconds: f64, bpm: f64) -> Part {
    Part {
        seconds,
        bpm,
        kick: true,
        shift: 0.0,
    }
}

#[test]
fn a_bar_cue_ends_on_bar_lines_through_an_octave_change() -> Result<()> {
    let report = play(&[steady(35.0, 100.0), steady(40.0, 200.0)], &[])?;
    check(&report, 20.0, "octave change")
}

#[test]
fn a_bar_cue_ends_on_bar_lines_through_a_relearn() -> Result<()> {
    // The kick moves half a beat, as a track cut in at another place does.
    let later = Part {
        shift: 0.5,
        ..steady(40.0, 124.0)
    };
    let report = play(&[steady(35.0, 124.0), later], &[])?;
    check(&report, 20.0, "relearn")
}

#[test]
fn a_bar_cue_ends_on_bar_lines_through_a_break_and_the_drop() -> Result<()> {
    let hush = Part {
        kick: false,
        ..steady(16.0, 128.0)
    };
    let report = play(&[steady(35.0, 128.0), hush, steady(30.0, 128.0)], &[])?;
    check(&report, 20.0, "break and drop")
}

#[test]
fn a_bar_cue_ends_on_bar_lines_through_a_source_switch() -> Result<()> {
    let parts = [steady(70.0, 120.0)];
    check(
        &play(&parts, &[(30.0, Act::Switch(3.0))])?,
        20.0,
        "switch ahead",
    )?;
    check(
        &play(&parts, &[(30.0, Act::Switch(-2.0))])?,
        20.0,
        "switch back",
    )
}

#[test]
fn a_bar_cue_ends_on_a_bar_line_after_a_tap_mid_cue() -> Result<()> {
    let report = play(&[steady(70.0, 120.0)], &[(30.3, Act::Tap)])?;
    check(&report, 20.0, "tap")
}

#[test]
fn a_hand_seek_and_thirty_seconds_more_still_end_on_a_bar_line() -> Result<()> {
    let parts = [steady(110.0, 120.0)];
    let report = play(&parts, &[(25.0, Act::Extend(30.0))])?;
    // The cue running at 25 s (eight beats at 120 BPM is 4 s) ran on for
    // thirty seconds more, and ended on a bar line.
    let running = report
        .starts
        .iter()
        .rev()
        .find(|s| s.time <= 25.0)
        .ok_or_else(|| anyhow!("no cue running at 25 s"))?;
    let next = report
        .starts
        .iter()
        .find(|s| s.index == running.index + 1)
        .ok_or_else(|| anyhow!("the extended cue never ended"))?;
    ensure!(
        next.time - running.time >= 33.5,
        "the extended cue lasted {:.2} s, under 4 s + 30 s",
        next.time - running.time
    );
    ensure!(next.on_bar_line, "the extended cue ended off a bar line");
    check(&report, 70.0, "extend")?;
    let seek = play(&parts, &[(25.0, Act::Jump(9))])?;
    ensure!(
        seek.starts.iter().any(|s| s.by_hand && s.index == 9),
        "the hand seek did not land on cue 9"
    );
    check(&seek, 40.0, "seek")
}

/// A MIDI clock followed as the app follows one, over the real tracker, the
/// real analyser and the reader the playlist clock uses: Start mid-song, the
/// cable out for ten seconds in the middle of a bar, and back with no Start
/// (D1163). The clock came back at a place it could not know, and that place was
/// reported as certain.
#[test]
fn a_midi_clock_unplugged_and_back_leaves_the_bar_to_the_music() -> Result<()> {
    const BPM: f64 = 120.0;
    const START: f64 = 30.0;
    const OUT: f64 = 41.3;
    // Twenty and a half beats: a count that went on from where it was is off.
    const BACK: f64 = 51.55;
    let samples = music(&[steady(100.0, BPM)]);
    let mut analyzer = Analyzer::new(RATE);
    let reader = BeatReader::new();
    let clock = strobe_io::clock::MidiClock::default();
    let mixer: std::sync::Arc<str> = std::sync::Arc::from("mixer");
    let zero = std::time::Instant::now();
    let at = |seconds: f64| zero + std::time::Duration::from_secs_f64(seconds);
    let tick = 60.0 / BPM / 24.0;
    let mut sent = 0_u64;
    let mut started = false;
    let mut followed = false;
    let mut told = 0_usize;
    // Bar positions off the music's, while the clock is told of and after the
    // cable is back and the estimate has had time to learn.
    let (mut worst_told, mut worst_after) = (0.0_f64, 0.0_f64);
    let (mut wrong_soon, mut sure_after) = (0_usize, 0_usize);
    let per_frame = f64::from(RATE) / f64::from(FPS);
    let mut consumed = 0_usize;
    let mut frame = 0_u64;
    while consumed < samples.len() {
        frame += 1;
        let now = frame as f64 / f64::from(FPS);
        let target = ((frame as f64 * per_frame).round() as usize).min(samples.len());
        analyzer.push(
            samples
                .get(consumed..target)
                .ok_or_else(|| anyhow!("slice"))?,
        );
        consumed = target;
        // The mixer sends its ticks throughout; the music's bars start at 0.
        if !started && now >= START {
            started = true;
            clock.byte(&mixer, 0xFA, at(START));
        }
        while sent as f64 * tick <= now {
            let when = sent as f64 * tick;
            if !(OUT..BACK).contains(&when) {
                clock.byte(&mixer, 0xF8, at(when));
            }
            sent += 1;
        }
        // As `Capture` and the app do it, once a frame.
        match clock.bpm(at(now)) {
            Some(bpm) => {
                analyzer.set_bpm(bpm);
                followed = true;
            }
            None if followed => {
                analyzer.clear_manual_tempo();
                followed = false;
            }
            None => {}
        }
        if let Some(beat) = clock.take_sync() {
            analyzer.sync_beat_in_bar(f64::from(beat));
        }
        if let Some(beat) = clock.beat_in_bar(at(now)) {
            analyzer.follow_beat_in_bar(f64::from(beat));
        }
        let latest = analyzer.analyze(1.0 / FPS);
        let beat = reader.read(&latest.scalars, latest.grid_beats, latest.downbeat);
        let truth = now * BPM / 60.0;
        let off = ((beat.beats - beat.downbeat - truth + 2.0).rem_euclid(4.0) - 2.0).abs();
        let certain = latest.downbeat[1] >= 1.0;
        if (START + 1.0..OUT).contains(&now) {
            told += usize::from(certain);
            worst_told = worst_told.max(off);
        } else if (BACK..80.0).contains(&now) {
            wrong_soon += usize::from(latest.downbeat[1] >= 0.5 && off > 0.15);
        } else if now > 80.0 {
            sure_after += usize::from(latest.downbeat[1] >= 0.5);
            worst_after = worst_after.max(off);
        }
    }
    ensure!(
        told > 500 && worst_told < 0.15,
        "told: {told} frames, {worst_told:.2} beats off"
    );
    ensure!(
        wrong_soon == 0,
        "{wrong_soon} frames sure of a wrong bar since the cable came back"
    );
    ensure!(
        sure_after > 1000 && worst_after < 0.15,
        "the music's own bar afterwards: {sure_after} frames sure, {worst_after:.2} beats off"
    );
    Ok(())
}

// ============================================================================
// Module:       strobe_audio::behaviour
// Description:  End-to-end tests of the analyser on synthetic signals: tempo,
//               beats, band isolation, silence, ranges, frame-rate
//               independence, texture shapes, manual controls.
//
// Dependencies: crate::fixtures (signals), crate::analyzer, crate::offline
// ============================================================================

//! Behaviour tests.
//!
//! These run the whole analyser, not its parts: a synthesised signal goes
//! in through [`Analyzer::push`] and the SSF uniforms come out of
//! [`Analyzer::analyze`], exactly as a render loop would use them.

use crate::response::Response;
use crate::window::Window;
use anyhow::{Result, anyhow};
use strobe_scene::audio::{SCALARS, silent_value};

use crate::analyzer::Analyzer;
use crate::fixtures::{self, FPS, RATE};
use crate::frame::{AudioFrame, Layout};
use crate::offline;

/// The value of `name` in `frame`, as a test error if there is none.
fn get(frame: &AudioFrame, name: &str) -> Result<f32> {
    frame
        .scalar(name)
        .ok_or_else(|| anyhow!("no scalar called {name}"))
}

/// Beats a kick pattern contains, matching [`fixtures::kicks`].
fn beats_in(bpm: f32, seconds: f32) -> usize {
    let period = 60.0 / bpm;
    let mut count = 0;
    while 0.2 + count as f32 * period < seconds {
        count += 1;
    }
    count
}

/// Rising edges of an impulse trace: frames that reach full height after
/// being well below it.
fn impulses(trace: &[f32]) -> usize {
    trace
        .windows(2)
        .filter(|pair| pair[1] > 0.99 && pair[0] < 0.9)
        .count()
}

/// Runs a 20 s kick pattern and checks tempo, confidence and beat counts.
/// Returns the BPM error so the numbers can be read with `--nocapture`.
fn check_tempo(bpm: f32, accepted: &[f32]) -> Result<f32> {
    let seconds = 20.0;
    let signal = fixtures::kicks(bpm, seconds, RATE);
    let mut analyzer = Analyzer::new(RATE);
    let mut on_beat = Vec::new();
    offline::run(&mut analyzer, &signal, FPS, |_, frame| {
        on_beat.push(frame.scalar("syn_OnBeat").unwrap_or(f32::NAN));
    });
    let frame = analyzer.frame();
    let measured = get(frame, "syn_BPM")?;
    let error = accepted
        .iter()
        .map(|target| (measured - target).abs())
        .fold(f32::MAX, f32::min);
    eprintln!("kick {bpm} BPM: measured {measured:.2}, error {error:.2}");
    assert!(
        error <= 2.0,
        "{bpm} BPM kick measured {measured}, expected one of {accepted:?} within 2"
    );
    let confidence = get(frame, "syn_BPMConfidence")?;
    assert!(
        confidence > 0.5,
        "{bpm} BPM kick confidence {confidence} should exceed 0.5"
    );

    let expected = beats_in(bpm, seconds);
    let fired = impulses(&on_beat);
    assert!(
        fired.abs_diff(expected) <= 1,
        "OnBeat fired {fired} times for {expected} beats at {bpm} BPM"
    );
    let counted = get(frame, "syn_BeatTime")? as usize;
    assert!(
        counted.abs_diff(expected) <= 1,
        "BeatTime counted {counted} for {expected} beats at {bpm} BPM"
    );
    Ok(error)
}

#[test]
fn tempo_128_bpm() -> Result<()> {
    check_tempo(128.0, &[128.0])?;
    Ok(())
}

#[test]
fn tempo_100_bpm() -> Result<()> {
    check_tempo(100.0, &[100.0])?;
    Ok(())
}

#[test]
fn tempo_174_bpm() -> Result<()> {
    // Octave choice: 174 BPM is also 87 BPM at half time. The prior around
    // 120 BPM and the biased autocorrelation are meant to resolve to the
    // faster, true tempo, but half time is musically defensible, so it is
    // accepted here; the report states which one the analyser picks.
    check_tempo(174.0, &[174.0, 87.0])?;
    Ok(())
}

#[test]
fn the_beat_grid_is_phase_locked_to_the_kicks() -> Result<()> {
    // BPMTri is 0 on the beat and 1 half a beat later, so on frames where
    // a kick has just fired it should be near 0.
    let signal = fixtures::kicks(120.0, 20.0, RATE);
    let mut analyzer = Analyzer::new(RATE);
    let mut samples = Vec::new();
    offline::run(&mut analyzer, &signal, FPS, |time, frame| {
        if time > 10.0 && frame.scalar("syn_OnBeat").unwrap_or(0.0) > 0.99 {
            samples.push(frame.scalar("syn_BPMTri").unwrap_or(f32::NAN));
        }
    });
    assert!(samples.len() >= 10, "expected ten or more beats after 10 s");
    for tri in &samples {
        assert!(
            *tri < 0.25 || *tri > 0.75,
            "BPMTri should sit on a beat boundary when a kick fires, got {tri}"
        );
    }
    Ok(())
}

#[test]
fn bass_tone_raises_bass_not_high() -> Result<()> {
    let frame = fixtures::last_frame(&fixtures::tone(60.0, 0.5, 3.0, RATE), RATE, FPS);
    let bass = get(&frame, "syn_BassLevel")?;
    let high = get(&frame, "syn_HighLevel")?;
    assert!(bass > 0.8, "a 60 Hz tone should fill BassLevel, got {bass}");
    assert!(high < 0.01, "and leave HighLevel alone, got {high}");
    Ok(())
}

#[test]
fn ten_khz_tone_raises_high_not_bass() -> Result<()> {
    let frame = fixtures::last_frame(&fixtures::tone(10_000.0, 0.5, 3.0, RATE), RATE, FPS);
    let bass = get(&frame, "syn_BassLevel")?;
    let high = get(&frame, "syn_HighLevel")?;
    let mid = get(&frame, "syn_MidLevel")?;
    assert!(
        high > 0.8,
        "a 10 kHz tone should fill HighLevel, got {high}"
    );
    assert!(bass < 0.01, "and leave BassLevel alone, got {bass}");
    assert!(mid < 0.01, "and MidLevel too, got {mid}");
    Ok(())
}

#[test]
fn silence_gives_the_silent_values_and_never_nan() -> Result<()> {
    let signal = vec![0.0; RATE as usize * 10];
    let frame = fixtures::last_frame(&signal, RATE, FPS);
    for (name, value) in SCALARS.iter().zip(&frame.scalars) {
        assert!(value.is_finite(), "{name} is {value} after 10 s of silence");
        assert!(
            (value - silent_value(name)).abs() < 1e-6,
            "{name} should hold its silent value {} but is {value}",
            silent_value(name)
        );
    }
    for texel in &frame.spectrum {
        assert!(
            texel.iter().all(|v| v.is_finite()),
            "spectrum texels stay finite in silence"
        );
    }
    Ok(())
}

#[test]
fn a_dc_offset_in_a_silent_room_reads_as_silence() -> Result<()> {
    // Cheap USB microphones and line inputs often sit a little off zero.
    // A constant offset is not sound: through the Hann window it leaks
    // into the first bins, which the bass band covers, and must not read
    // as bass, as music playing, or as raw energy.
    for offset in [0.005_f32, -0.02] {
        let signal = vec![offset; RATE as usize * 10];
        let frame = fixtures::last_frame(&signal, RATE, FPS);
        let bass = get(&frame, "syn_BassLevel")?;
        let level = get(&frame, "syn_Level")?;
        let fade = get(&frame, "syn_FadeInOut")?;
        assert!(bass < 0.05, "offset {offset}: BassLevel {bass}");
        assert!(level < 0.05, "offset {offset}: Level {level}");
        assert!(
            fade < 0.2,
            "offset {offset}: FadeInOut {fade} says music is playing"
        );
        assert!(
            frame.energy[0] < crate::events::ABSENT,
            "offset {offset}: raw energy {} is not silence",
            frame.energy[0]
        );
        let waveform = frame.spectrum.iter().map(|texel| texel[3]);
        let off_centre = waveform.fold(0.0_f32, |most, v| most.max((v - 0.5).abs()));
        assert!(
            off_centre < 0.01,
            "offset {offset}: the waveform sits {off_centre} off its centre"
        );
    }
    Ok(())
}

#[test]
fn hostile_input_never_produces_nan() -> Result<()> {
    let mut signal = fixtures::noise(1.0, 2.0, RATE);
    for (i, sample) in signal.iter_mut().enumerate() {
        match i % 1000 {
            0 => *sample = f32::NAN,
            1 => *sample = f32::INFINITY,
            2 => *sample = 1.0e30,
            _ => {}
        }
    }
    let frame = fixtures::last_frame(&signal, RATE, FPS);
    for (name, value) in SCALARS.iter().zip(&frame.scalars) {
        assert!(value.is_finite(), "{name} is {value} after hostile input");
    }
    Ok(())
}

#[test]
fn levels_stay_in_range_under_a_clipped_square_wave() -> Result<()> {
    let signal = fixtures::square(100.0, 6.0, RATE);
    let mut analyzer = Analyzer::new(RATE);
    let mut worst: (f32, &str) = (0.0, "");
    let mut violations = Vec::new();
    offline::run(&mut analyzer, &signal, FPS, |_, frame| {
        for (name, value) in SCALARS.iter().zip(&frame.scalars) {
            let bounded = name.ends_with("Level")
                || name.ends_with("Hits")
                || name.ends_with("Presence")
                || *name == "syn_OnBeat"
                || *name == "syn_BPMConfidence"
                || *name == "syn_FadeInOut"
                || *name == "syn_Intensity";
            if bounded && !(0.0..=1.0).contains(value) {
                violations.push(format!("{name}={value}"));
            }
            if value.abs() > worst.0 {
                worst = (value.abs(), name);
            }
        }
    });
    assert!(
        violations.is_empty(),
        "bounded uniforms left 0..1: {:?}",
        violations.iter().take(5).collect::<Vec<_>>()
    );
    assert!(worst.0.is_finite(), "{} went non-finite", worst.1);
    Ok(())
}

#[test]
fn a_rebase_lets_a_much_quieter_source_read_loud_without_moving_the_clocks() -> Result<()> {
    let loud = fixtures::kicks(120.0, 6.0, RATE);
    let quiet: Vec<f32> = fixtures::kicks(120.0, 2.0, RATE)
        .iter()
        .map(|x| x * 0.03)
        .collect();
    let best_level = |rebase: bool| -> Result<(f32, f32, f32)> {
        let mut analyzer = Analyzer::new(RATE);
        analyzer.set_microphone(false);
        offline::run(&mut analyzer, &loud, FPS, |_, _| {});
        let before = get(analyzer.frame(), "syn_BeatTime")?;
        if rebase {
            analyzer.rebase_gain();
        }
        let mut best = 0.0_f32;
        let mut first_failure = Ok(());
        offline::run(
            &mut analyzer,
            &quiet[..RATE as usize],
            FPS,
            |_, frame| match get(frame, "syn_Level") {
                Ok(level) => best = best.max(level),
                Err(error) => first_failure = Err(error),
            },
        );
        first_failure?;
        let after = get(analyzer.frame(), "syn_BeatTime")?;
        Ok((best, before, after))
    };
    let (kept, _, _) = best_level(false)?;
    let (rebased, before, after) = best_level(true)?;
    assert!(
        rebased > 0.5,
        "a source 30 dB down reads above 0.5 within a second after a rebase: {rebased}"
    );
    assert!(
        kept < rebased,
        "without it the old peak holds it down: {kept}"
    );
    assert!(
        after >= before,
        "the beat clock carried on: {before} then {after}"
    );
    Ok(())
}

#[test]
fn reactivity_scales_levels_and_stays_clamped() -> Result<()> {
    let signal = fixtures::tone(60.0, 0.05, 3.0, RATE);
    let level_with = |gain: f32| -> Result<f32> {
        let mut analyzer = Analyzer::new(RATE);
        analyzer.set_reactivity(gain);
        offline::run(&mut analyzer, &signal, FPS, |_, _| {});
        get(analyzer.frame(), "syn_BassHits")?;
        get(analyzer.frame(), "syn_Level")
    };
    let half = level_with(0.5)?;
    let full = level_with(1.0)?;
    let boosted = level_with(4.0)?;
    assert!(
        half < full,
        "half reactivity ({half}) is below neutral ({full})"
    );
    assert!(boosted <= 1.0, "gain is clamped to 1.0, got {boosted}");
    Ok(())
}

#[test]
fn audio_speed_scales_the_clocks_not_the_beat_counter() -> Result<()> {
    let signal = fixtures::kicks(120.0, 8.0, RATE);
    let run = |speed: f32| -> Result<(f32, f32)> {
        let mut analyzer = Analyzer::new(RATE);
        analyzer.set_audio_speed(speed);
        offline::run(&mut analyzer, &signal, FPS, |_, _| {});
        let frame = analyzer.frame();
        Ok((get(frame, "syn_Time")?, get(frame, "syn_BeatTime")?))
    };
    let (slow_time, slow_beats) = run(1.0)?;
    let (fast_time, fast_beats) = run(2.0)?;
    assert!(
        (fast_time / slow_time - 2.0).abs() < 0.05,
        "doubling audio speed doubles the clock: {slow_time} vs {fast_time}"
    );
    assert_eq!(slow_beats, fast_beats, "beats are counted, not scaled");
    Ok(())
}

#[test]
fn clocks_advance_faster_when_louder() -> Result<()> {
    // Levels are normalised to the track's own recent peak, so loudness is
    // relative: the same tone drops to a tenth of its amplitude halfway
    // through, and its clocks must slow down accordingly.
    let mut signal = fixtures::tone(440.0, 0.5, 2.0, RATE);
    signal.extend(fixtures::tone(440.0, 0.05, 2.0, RATE));
    let mut analyzer = Analyzer::new(RATE);
    let mut mid = Vec::new();
    let mut curved = Vec::new();
    offline::run(&mut analyzer, &signal, FPS, |time, frame| {
        mid.push((time, frame.scalar("syn_MidTime").unwrap_or(f32::NAN)));
        curved.push((time, frame.scalar("syn_CurvedTime").unwrap_or(f32::NAN)));
    });
    let gain = |series: &[(f32, f32)], from: f32, to: f32| -> f32 {
        let at = |t: f32| {
            series
                .iter()
                .min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs()))
                .map_or(0.0, |p| p.1)
        };
        at(to) - at(from)
    };
    let loud = gain(&mid, 1.0, 2.0);
    let quiet = gain(&mid, 3.0, 4.0);
    assert!(
        loud > 3.0 * quiet,
        "MidTime advanced {loud} in the loud second and {quiet} in the quiet one"
    );
    let loud = gain(&curved, 1.0, 2.0);
    let quiet = gain(&curved, 3.0, 4.0);
    assert!(
        loud > 20.0 * quiet.max(1e-6),
        "CurvedTime is convex: {loud} loud against {quiet} quiet"
    );
    Ok(())
}

#[test]
fn smoothed_levels_match_at_30_and_60_calls_a_second() -> Result<()> {
    let signal = fixtures::kicks(128.0, 2.0, RATE);
    let at = |fps: f32| -> Result<Vec<f32>> {
        let frame = fixtures::last_frame(&signal, RATE, fps);
        [
            "syn_Level",
            "syn_BassLevel",
            "syn_MidLevel",
            "syn_HighLevel",
        ]
        .iter()
        .map(|name| get(&frame, name))
        .collect()
    };
    let (slow, fast) = (at(30.0)?, at(60.0)?);
    for ((a, b), name) in slow.iter().zip(&fast).zip(["Level", "Bass", "Mid", "High"]) {
        assert!(
            (a - b).abs() < 0.12,
            "{name} differs between 30 fps ({a}) and 60 fps ({b})"
        );
    }
    // A steady tone removes the one legitimate difference: where in a
    // decaying kick the final frame happens to land.
    let steady = fixtures::tone(200.0, 0.3, 2.0, RATE);
    let a = get(&fixtures::last_frame(&steady, RATE, 30.0), "syn_MidLevel")?;
    let b = get(&fixtures::last_frame(&steady, RATE, 60.0), "syn_MidLevel")?;
    assert!(
        (a - b).abs() < 0.01,
        "a steady tone settles identically at 30 ({a}) and 60 ({b}) fps"
    );
    Ok(())
}

#[test]
fn clocks_are_frame_rate_independent() -> Result<()> {
    let signal = fixtures::tone(200.0, 0.3, 4.0, RATE);
    let a = get(&fixtures::last_frame(&signal, RATE, 30.0), "syn_MidTime")?;
    let b = get(&fixtures::last_frame(&signal, RATE, 60.0), "syn_MidTime")?;
    assert!(
        (a / b - 1.0).abs() < 0.03,
        "a clock integrates real time at any call rate: {a} at 30, {b} at 60"
    );
    Ok(())
}

#[test]
fn the_same_input_gives_bit_identical_output() -> Result<()> {
    let signal = fixtures::kicks(128.0, 6.0, RATE);
    let a = fixtures::last_frame(&signal, RATE, FPS);
    let b = fixtures::last_frame(&signal, RATE, FPS);
    assert_eq!(a, b, "the analyser is deterministic");
    Ok(())
}

#[test]
fn texture_shapes_and_ranges() -> Result<()> {
    let signal = fixtures::tone(1000.0, 0.5, 2.0, RATE);
    let frame = fixtures::last_frame(&signal, RATE, FPS);
    assert_eq!(frame.scalars.len(), SCALARS.len(), "one scalar per name");
    assert_eq!(
        frame.spectrum.len(),
        1024,
        "syn_Spectrum is 1024 wide (D269)"
    );
    assert_eq!(frame.level_trail.len(), 256, "syn_LevelTrail is 256 wide");
    assert_eq!(frame.shadertoy.len(), 1024, "Shadertoy texture is 512x2");
    for (i, texel) in frame.spectrum.iter().enumerate() {
        assert!(
            texel.iter().all(|v| (0.0..=1.0).contains(v)),
            "spectrum texel {i} out of range: {texel:?}"
        );
    }
    for texel in &frame.level_trail {
        assert!(
            texel.iter().all(|v| (0.0..=1.0).contains(v)),
            "trail texel out of range: {texel:?}"
        );
    }

    // The 1 kHz peak: raw is linear in frequency, juiced is logarithmic. A
    // loud tone saturates several neighbouring texels at 1.0, so the peak is
    // the middle of the run that reaches the maximum, not its last texel.
    let peak_of = |channel: usize| {
        let top = frame
            .spectrum
            .iter()
            .map(|texel| texel[channel])
            .fold(f32::MIN, f32::max);
        let at_top = |texel: &[f32; 4]| texel[channel] >= top - 1e-6;
        let first = frame.spectrum.iter().position(at_top).unwrap_or(0);
        let last = frame.spectrum.iter().rposition(at_top).unwrap_or(first);
        (first + last) / 2
    };
    let raw_peak = peak_of(0);
    let width = frame.spectrum.len() as f32;
    let expected_raw = (1000.0 / 24_000.0 * width) as usize;
    assert!(
        raw_peak.abs_diff(expected_raw) <= 1,
        "raw FFT peak at texel {raw_peak}, expected near {expected_raw}"
    );
    let juiced_peak = peak_of(1);
    let expected_juiced = ((1000.0_f32 / 30.0).ln() / (16_000.0_f32 / 30.0).ln() * width) as usize;
    // Four texels at 256 wide: the same stretch of the log axis at any width.
    let juiced_slack = (4.0 * width / 256.0) as usize;
    assert!(
        juiced_peak.abs_diff(expected_juiced) <= juiced_slack,
        "juiced peak at texel {juiced_peak}, expected near {expected_juiced}"
    );

    // Shadertoy row 0: 1 kHz of 24 kHz across 512 columns.
    let (spectrum_row, wave_row) = frame.shadertoy.split_at(512);
    let toy_peak = spectrum_row
        .iter()
        .enumerate()
        .max_by_key(|(_, v)| **v)
        .map_or(0, |(i, _)| i);
    assert!(
        toy_peak.abs_diff((1000.0 / 24_000.0 * 512.0) as usize) <= 2,
        "Shadertoy spectrum peak at column {toy_peak}"
    );
    let peak_byte = spectrum_row.iter().copied().max().unwrap_or(0);
    assert!(peak_byte > 150, "a -6 dBFS tone is bright, got {peak_byte}");
    let wave_swing = wave_row.iter().copied().max().unwrap_or(128) as i32
        - wave_row.iter().copied().min().unwrap_or(128) as i32;
    assert!(
        wave_swing > 100,
        "the waveform row swings, got {wave_swing}"
    );
    Ok(())
}

#[test]
fn a_silent_frame_has_a_dark_spectrum_and_a_centred_waveform() -> Result<()> {
    let frame = fixtures::last_frame(&vec![0.0; RATE as usize], RATE, FPS);
    assert!(
        frame.spectrum.iter().all(|t| t[0] == 0.0 && t[1] == 0.0),
        "no energy in silence"
    );
    assert!(
        frame.spectrum.iter().all(|t| (t[3] - 0.5).abs() < 1e-6),
        "waveform sits on the centre line"
    );
    assert!(
        frame.shadertoy[512..].iter().all(|b| *b == 128),
        "Shadertoy waveform row is 128 at silence"
    );
    Ok(())
}

#[test]
fn texture_widths_follow_the_layout() -> Result<()> {
    let layout = Layout {
        spectrum_len: 64,
        trail_len: 100,
        trail_seconds: 2.0,
        shadertoy_width: 200,
    };
    let mut analyzer = Analyzer::with_layout(RATE, layout);
    let signal = fixtures::tone(500.0, 0.4, 1.0, RATE);
    offline::run(&mut analyzer, &signal, FPS, |_, _| {});
    let frame = analyzer.frame();
    assert_eq!(frame.spectrum.len(), 64, "spectrum width");
    assert_eq!(frame.level_trail.len(), 100, "trail width");
    assert_eq!(frame.shadertoy.len(), 400, "Shadertoy width x 2");
    assert!(
        frame.spectrum.iter().any(|t| t[1] > 0.3),
        "a narrower texture still carries the tone"
    );
    Ok(())
}

#[test]
fn the_level_trail_runs_newest_first() -> Result<()> {
    let mut analyzer = Analyzer::new(RATE);
    let quiet = vec![0.0; RATE as usize];
    let loud = fixtures::tone(200.0, 0.5, 1.0, RATE);
    offline::run(&mut analyzer, &quiet, FPS, |_, _| {});
    offline::run(&mut analyzer, &loud, FPS, |_, _| {});
    let trail = &analyzer.frame().level_trail;
    let newest = trail.first().map_or(0.0, |t| t[0]);
    let oldest = trail.last().map_or(1.0, |t| t[0]);
    assert!(newest > 0.5, "index 0 is now, loud: {newest}");
    assert!(
        oldest < 0.1,
        "the far end is a second-plus ago, quiet: {oldest}"
    );
    Ok(())
}

#[test]
fn frame_storage_is_stable() -> Result<()> {
    // analyze() allocates nothing by construction; the observable
    // consequence is that the output buffers never move or grow.
    let mut analyzer = Analyzer::new(RATE);
    let before = {
        let f = analyzer.frame();
        (
            f.scalars.as_ptr(),
            f.scalars.capacity(),
            f.spectrum.as_ptr(),
            f.spectrum.capacity(),
            f.level_trail.as_ptr(),
            f.shadertoy.as_ptr(),
        )
    };
    let signal = fixtures::kicks(128.0, 5.0, RATE);
    offline::run(&mut analyzer, &signal, FPS, |_, _| {});
    let f = analyzer.frame();
    let after = (
        f.scalars.as_ptr(),
        f.scalars.capacity(),
        f.spectrum.as_ptr(),
        f.spectrum.capacity(),
        f.level_trail.as_ptr(),
        f.shadertoy.as_ptr(),
    );
    assert_eq!(
        before, after,
        "frame buffers were reallocated during analysis"
    );
    Ok(())
}

#[test]
fn a_late_caller_does_not_wedge_the_analyser() -> Result<()> {
    // Pushing far more than the history holds between two analyze calls
    // must skip ahead, not panic or read stale data.
    let mut analyzer = Analyzer::new(RATE);
    analyzer.push(&fixtures::tone(60.0, 0.5, 5.0, RATE));
    analyzer.analyze(0.016);
    analyzer.analyze(0.016);
    let bass = get(analyzer.frame(), "syn_BassLevel")?;
    assert!(
        bass.is_finite(),
        "level stays finite after a flood, got {bass}"
    );
    Ok(())
}

#[test]
fn a_stalled_input_decays_to_silence() -> Result<()> {
    let mut analyzer = Analyzer::new(RATE);
    offline::run(
        &mut analyzer,
        &fixtures::tone(200.0, 0.5, 2.0, RATE),
        FPS,
        |_, _| {},
    );
    assert!(
        get(analyzer.frame(), "syn_Level")? > 0.5,
        "loud before the stall"
    );
    for _ in 0..180 {
        analyzer.analyze(1.0 / 60.0);
    }
    let level = get(analyzer.frame(), "syn_Level")?;
    assert!(
        level < 0.01,
        "no new samples for 3 s means silence, got {level}"
    );
    Ok(())
}

#[test]
fn a_stalled_input_darkens_the_spectrum_and_centres_the_waveform() -> Result<()> {
    // WASAPI loopback delivers no packets while nothing plays, and a lost
    // device delivers none while it is reopened. The textures must fall to
    // silence with the levels, not hold the last hop on screen.
    let mut analyzer = Analyzer::new(RATE);
    offline::run(
        &mut analyzer,
        &fixtures::tone(200.0, 0.5, 2.0, RATE),
        FPS,
        |_, _| {},
    );
    let lit = |frame: &AudioFrame| {
        frame
            .spectrum
            .iter()
            .map(|texel| texel[0].max(texel[1]).max(texel[2]))
            .fold(0.0_f32, f32::max)
    };
    assert!(lit(analyzer.frame()) > 0.5, "the tone lights the spectrum");
    for _ in 0..180 {
        analyzer.analyze(1.0 / 60.0);
    }
    let frame = analyzer.frame();
    let brightest = lit(frame);
    assert!(
        brightest < 0.05,
        "3 s without samples still shows a spectrum at {brightest}"
    );
    let wave = frame
        .spectrum
        .iter()
        .map(|texel| (texel[3] - 0.5).abs())
        .fold(0.0_f32, f32::max);
    assert!(wave < 1e-6, "the waveform is still drawn {wave} off centre");
    let width = frame.shadertoy_width();
    let (toy_spectrum, toy_wave) = frame.shadertoy.split_at(width);
    assert!(
        toy_spectrum.iter().all(|byte| *byte < 13),
        "the Shadertoy spectrum row stays lit"
    );
    assert!(
        toy_wave.iter().all(|byte| *byte == 128),
        "the Shadertoy waveform row is not centred"
    );
    Ok(())
}

#[test]
fn tap_tempo_and_nudge_override_the_estimate() -> Result<()> {
    let mut analyzer = Analyzer::new(RATE);
    analyzer.tap(0.0);
    analyzer.tap(0.5);
    analyzer.tap(1.0);
    assert!(analyzer.manual_tempo(), "tapping takes manual control");
    // Let the published tempo glide to the target.
    for _ in 0..240 {
        analyzer.analyze(1.0 / 60.0);
    }
    let bpm = get(analyzer.frame(), "syn_BPM")?;
    assert!(
        (bpm - 120.0).abs() < 0.5,
        "taps 0.5 s apart are 120 BPM, got {bpm}"
    );

    analyzer.nudge_bpm(10.0);
    for _ in 0..240 {
        analyzer.analyze(1.0 / 60.0);
    }
    let nudged = get(analyzer.frame(), "syn_BPM")?;
    assert!(
        (nudged - 130.0).abs() < 0.5,
        "nudged up by 10, got {nudged}"
    );

    analyzer.clear_manual_tempo();
    assert!(!analyzer.manual_tempo(), "clearing returns control");
    Ok(())
}

#[test]
fn noise_does_not_look_like_a_steady_tempo() -> Result<()> {
    let frame = fixtures::last_frame(&fixtures::noise(0.3, 15.0, RATE), RATE, FPS);
    let confidence = get(&frame, "syn_BPMConfidence")?;
    assert!(
        confidence < 0.5,
        "white noise has no tempo, but confidence is {confidence}"
    );
    Ok(())
}

#[test]
fn works_at_other_sample_rates() -> Result<()> {
    for rate in [22_050_u32, 44_100, 96_000] {
        let signal = fixtures::kicks(120.0, 12.0, rate);
        let frame = fixtures::last_frame(&signal, rate, FPS);
        let bpm = get(&frame, "syn_BPM")?;
        assert!(
            (bpm - 120.0).abs() < 3.0,
            "120 BPM kick at {rate} Hz measured {bpm}"
        );
    }
    Ok(())
}

#[test]
fn a_louder_kick_on_one_is_found_as_the_downbeat_at_every_phase() -> Result<()> {
    let seconds = 40.0;
    for phase in 0..4_usize {
        // A kick every beat at 120 BPM, and a second kick on every fourth
        // beat starting `phase` beats in.
        let mut signal = fixtures::kicks(120.0, seconds, RATE);
        let delay = phase * RATE as usize / 2;
        let accents = fixtures::kicks(30.0, seconds, RATE);
        for (slot, accent) in signal.iter_mut().skip(delay).zip(accents) {
            *slot += accent;
        }
        let mut analyzer = Analyzer::new(RATE);
        // The grid beat a fifth of a beat after each accented kick of the
        // last ten seconds.
        let mut downbeats = Vec::new();
        offline::run(&mut analyzer, &signal, FPS, |time, frame| {
            let since = time - 0.2 - 0.5 * phase as f32 - 0.1;
            let bar = since / 2.0;
            if time > seconds - 10.0 && bar.fract() < 1.0 / FPS / 2.0 && since > 0.0 {
                downbeats.push((frame.grid_beats.round() as i64, frame.downbeat));
            }
        });
        assert!(downbeats.len() >= 4, "phase {phase}: sampled {downbeats:?}");
        for (beat, [offset, confidence]) in downbeats {
            assert!(
                confidence > 0.5,
                "phase {phase}: sure by now, got {confidence}"
            );
            assert_eq!(
                (beat - offset as i64).rem_euclid(4),
                0,
                "phase {phase}: the accented kick is on grid beat {beat}, offset {offset}"
            );
        }
    }
    Ok(())
}

#[test]
fn even_kicks_report_no_downbeat_at_any_tempo() {
    for bpm in [97.0, 120.0, 123.5, 128.0, 140.0, 174.0] {
        let signal = fixtures::kicks(bpm, 40.0, RATE);
        let frame = fixtures::last_frame(&signal, RATE, FPS);
        assert!(
            frame.downbeat[1] < 0.1,
            "{bpm} BPM, every beat alike: {:?}",
            frame.downbeat
        );
    }
}

#[test]
fn silence_is_timed_in_audio_time_not_twice() -> Result<()> {
    // A caller that analyses more often than a hop of samples arrives (240
    // calls a second at 48 kHz: 200 samples a call, a hop every 2.56 calls)
    // makes many calls with no new hop. Those used to add their `dt` to the
    // quiet time on top of the hops' own, so 2.2 s of silence counted as
    // about 3.5 s and the music was declared stopped before SILENCE_HOLD
    // (2.5 s) had passed.
    let mut analyzer = Analyzer::new(RATE);
    offline::run(
        &mut analyzer,
        &fixtures::tone(200.0, 0.5, 8.0, RATE),
        240.0,
        |_, _| {},
    );
    let before = get(analyzer.frame(), "syn_FadeInOut")?;
    assert!(before > 0.9, "the fade is up after 8 s of music: {before}");
    let silence = vec![0.0_f32; (2.2 * RATE as f32) as usize];
    offline::run(&mut analyzer, &silence, 240.0, |_, _| {});
    let after = get(analyzer.frame(), "syn_FadeInOut")?;
    assert!(
        after >= before - 0.005,
        "2.2 s of silence is inside the 2.5 s hold: fade went {before} -> {after}"
    );
    Ok(())
}

/// `loud` seconds of kicks, then `quiet` seconds of them 14 dB down: the
/// mean of `name` over the last three seconds.
fn level_in_a_quiet_part(response: Response, quiet: f32, name: &str) -> Result<f32> {
    let loud = fixtures::kicks(120.0, 30.0, RATE);
    let part: Vec<f32> = fixtures::kicks(120.0, quiet, RATE)
        .into_iter()
        .map(|x| 0.2 * x)
        .collect();
    let mut analyzer = Analyzer::new(RATE);
    analyzer.set_response(response);
    let mut sum = (0.0, 0.0);
    let samples: Vec<f32> = loud.into_iter().chain(part).collect();
    offline::run(&mut analyzer, &samples, FPS, |time, frame| {
        if time > 27.0 + quiet {
            sum.0 += frame.scalar(name).unwrap_or(f32::NAN);
            sum.1 += 1.0;
        }
    });
    Ok(sum.0 / sum.1)
}

#[test]
fn a_quiet_part_stays_quieter_and_the_contrast_setting_evens_it_out() -> Result<()> {
    let even = Response {
        contrast: 0.0,
        ..Response::default()
    };
    let full = level_in_a_quiet_part(Response::default(), 0.0, "syn_Level")?;
    let kept = level_in_a_quiet_part(Response::default(), 30.0, "syn_Level")?;
    let evened = level_in_a_quiet_part(even, 30.0, "syn_Level")?;
    assert!(kept < 0.6 * full, "after 30 s: {kept} against {full}");
    assert!(evened > 0.9 * full, "evened out: {evened} against {full}");
    Ok(())
}

#[test]
fn a_bands_gain_moves_that_band_alone() -> Result<()> {
    let half = Response {
        bands: [0.5, 1.0, 1.0, 1.0],
        ..Response::default()
    };
    for (name, share) in [
        ("syn_BassLevel", 0.5),
        ("syn_Level", 1.0),
        ("syn_MidLevel", 1.0),
    ] {
        let plain = level_in_a_quiet_part(Response::default(), 0.0, name)?;
        let turned = level_in_a_quiet_part(half, 0.0, name)?;
        assert!(
            (turned - share * plain).abs() < 1e-3,
            "{name}: {turned} against {plain}"
        );
    }
    Ok(())
}

/// The frame's window reading over the last second of `samples`, the mean
/// of each, with the window at `low` to `high` Hz.
fn window_over(samples: &[f32], low: f32, high: f32) -> [f32; 2] {
    let mut analyzer = Analyzer::new(RATE);
    analyzer.set_window(Window::new(low, high));
    let end = samples.len() as f32 / RATE as f32;
    let mut sum = [0.0; 2];
    let mut frames = 0.0;
    offline::run(&mut analyzer, samples, FPS, |time, frame| {
        if time > end - 1.0 {
            sum[0] += frame.window[0];
            sum[1] += frame.window[1];
            frames += 1.0;
        }
    });
    sum.map(|total| total / frames)
}

#[test]
fn the_window_hears_a_tone_inside_it_and_none_outside() {
    let tone = fixtures::tone(1_000.0, 0.5, 6.0, RATE);
    let [inside, _] = window_over(&tone, 800.0, 1_250.0);
    assert!(inside > 0.8, "a tone in the middle fills it: {inside}");
    for (low, high) in [(100.0, 300.0), (4_000.0, 9_000.0)] {
        let [outside, _] = window_over(&tone, low, high);
        assert!(
            outside < 0.05,
            "{low} to {high} Hz hears nothing: {outside}"
        );
    }
}

/// A tone that starts anew twice a second and fades.
fn plucks(freq: f32, seconds: f32) -> Vec<f32> {
    fixtures::tone(freq, 0.5, seconds, RATE)
        .into_iter()
        .enumerate()
        .map(|(n, x)| {
            let since = (n as f32 / RATE as f32 * 2.0).fract() / 2.0;
            // 5 ms up, so the start is no click in every other band.
            x * (since / 0.005).min(1.0) * (-since / 0.06).exp()
        })
        .collect()
}

/// How many times the window's hits rose past a half in four seconds that
/// end a fifth of a second before the sound does, so none is cut short.
fn window_hits(samples: &[f32], low: f32, high: f32) -> usize {
    let mut analyzer = Analyzer::new(RATE);
    analyzer.set_window(Window::new(low, high));
    let end = samples.len() as f32 / RATE as f32;
    let (mut before, mut hits) = (0.0, 0);
    offline::run(&mut analyzer, samples, FPS, |time, frame| {
        let now = frame.window[1];
        if time > end - 4.2 && time < end - 0.2 && before < 0.5 && now >= 0.5 {
            hits += 1;
        }
        before = now;
    });
    hits
}

#[test]
fn the_window_counts_the_hits_inside_it_under_louder_ones_outside() {
    // Kicks at 120 a minute, and a quieter pluck at 3 kHz between them.
    let mut samples = fixtures::kicks(120.0, 10.0, RATE);
    let offbeat = (0.45 * RATE as f32) as usize;
    let mut quiet = vec![0.0; offbeat];
    quiet.extend(plucks(3_000.0, 9.5).into_iter().map(|x| 0.2 * x));
    for (slot, x) in samples.iter_mut().zip(quiet) {
        *slot += x;
    }
    assert_eq!(window_hits(&samples, 2_500.0, 3_500.0), 8, "the plucks");
    assert_eq!(window_hits(&samples, 40.0, 120.0), 8, "the kicks");
}

#[test]
fn a_hit_outside_the_window_is_not_one_in_it() {
    // Swelling and fading over 60 ms each: a sharper start is a click, and
    // a click is in every band.
    let bursts: Vec<f32> = fixtures::tone(3_000.0, 0.5, 8.0, RATE)
        .into_iter()
        .enumerate()
        .map(|(n, x)| {
            let since = (n as f32 / RATE as f32 * 2.0).fract() / 2.0;
            let inside = (since / 0.12).min(1.0);
            x * 0.5 * (1.0 - (std::f32::consts::TAU * inside).cos())
        })
        .collect();
    assert_eq!(window_hits(&bursts, 2_500.0, 3_500.0), 8, "inside");
    assert_eq!(window_hits(&bursts, 40.0, 1_000.0), 0, "below");
    assert_eq!(window_hits(&bursts, 8_000.0, 15_000.0), 0, "above");
}

#[test]
fn a_moved_window_is_measured_by_what_it_hears_now() {
    // From a loud kick to a pluck 34 dB down: at the usual pace of
    // forgetting it would read a fiftieth for most of a minute.
    let mut samples = fixtures::kicks(120.0, 20.0, RATE);
    for (slot, x) in samples.iter_mut().zip(plucks(3_000.0, 20.0)) {
        *slot += 0.04 * x;
    }
    let mut analyzer = Analyzer::new(RATE);
    analyzer.set_window(Window::new(40.0, 120.0));
    let split = 15 * RATE as usize;
    let (first, second) = samples.split_at(split);
    offline::run(&mut analyzer, first, FPS, |_, _| {});
    analyzer.set_window(Window::new(2_500.0, 3_500.0));
    let mut high = 0.0_f32;
    offline::run(&mut analyzer, second, FPS, |time, frame| {
        if time > 3.0 {
            high = high.max(frame.window[0]);
        }
    });
    assert!(high > 0.5, "three seconds after the move it reads {high}");
}

#[test]
fn the_window_changes_no_uniform() {
    let samples = fixtures::kicks(120.0, 6.0, RATE);
    let run = |window: Option<Window>| {
        let mut analyzer = Analyzer::new(RATE);
        offline::run(&mut analyzer, &samples, FPS, |_, _| {});
        if let Some(window) = window {
            analyzer = Analyzer::new(RATE);
            analyzer.set_window(window);
            offline::run(&mut analyzer, &samples, FPS, |_, _| {});
        }
        analyzer.frame().clone()
    };
    let plain = run(None);
    let mut moved = run(Some(Window::new(5_000.0, 9_000.0)));
    assert_ne!(moved.window, plain.window, "the window itself did move");
    moved.window = plain.window;
    assert_eq!(moved, plain, "and nothing a scene reads did");
}

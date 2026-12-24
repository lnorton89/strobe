// ============================================================================
// Module:       strobe_app::ui::audio
// Description:  Settings' Audio page: the active source, the input device
//               picker, the frequency window, levels and hits, moments,
//               speed and tap tempo.
//
// Dependencies: egui; strobe-audio (device types); super::{form, model,
//               widgets}; crate::audio
// ============================================================================

//! The Audio page of Settings, in `super::form`'s grammar.
//!
//! It shows what the title bar's audio readout also shows (the active
//! source), because on stage the first question about a dead-looking show is
//! "is it hearing anything?". Missing audio is a state, not an error: the
//! picture stands still to it (never on a made-up beat, D1227), and this
//! section says so in the input row's status and note, and offers the two
//! things that fix it: the rescan button and choosing a device.
//!
//! The widgets only edit the model's values and push actions; the app owns
//! the settings, so they survive a scene change.

use super::form::{self, Row};
use super::model::{Action, AudioPanel};
use super::widgets;
use crate::audio::GAIN;
use crate::audio::{MAX_DELAY, TempoSource};
use crate::icon::Icon;
use crate::palette::Palette;
use strobe_audio::TempoReading;
use strobe_audio::capture::{ChannelPick, DeviceChoice, DeviceInfo, DeviceKind};
use strobe_audio::response::{Response, RoomNoise, Sensitivity};

/// The widest the device picker gets, in points.
const PICKER_WIDTH: f32 = 240.0;

/// The input row's title, also its entry in Settings' search.
pub const INPUT: &str = "Audio input";
/// The reactivity row's title.
pub const REACTIVITY: &str = "Reactivity";
/// The audio-speed row's title.
pub const SPEED: &str = "Audio speed";
/// The tempo row's title.
pub const TEMPO: &str = "Tempo";
/// The channel row's title.
pub const CHANNELS: &str = "Channels";
/// The audio delay row's title.
pub const SYNC: &str = "Audio sync";
/// The tempo source row's title.
pub const TEMPO_SOURCE: &str = "Tempo source";
/// The tempo reading row's title (P-25).
pub const TEMPO_READING: &str = "Tempo reading";

/// The room-noise row's title (D1227).
pub const ROOM: &str = "Room noise";
/// The band rows: title and what each band holds, bass first.
const BANDS: [(&str, &str); 4] = [
    ("Bass", "Kick drums and bass lines, 20 to 150 Hz."),
    (
        "Mid",
        "Voices, snares and most instruments, 150 Hz to 2 kHz.",
    ),
    ("Mid-high", "The bite of snares and synths, 2 to 6 kHz."),
    ("High", "Hats and cymbals, 6 to 16 kHz."),
];
/// The first band row's title, for Settings' search.
pub const BASS: &str = BANDS[0].0;
/// The rise row's title.
pub const RISE: &str = "Level rise";
/// The fall row's title.
pub const FALL: &str = "Level fall";
/// The hit-fade row's title.
pub const HIT_FADE: &str = "Hit fade";
/// The contrast row's title (D1228).
pub const CONTRAST: &str = "Quiet parts stay quiet";
/// The drop-sensitivity row's title.
pub const DROPS: &str = "Drops and breakdowns";
/// The new-song row's title.
pub const SONGS: &str = "New songs";

/// How many channels the picker offers: eight covers the interfaces a
/// laptop show meets.
const CHANNEL_CHOICES: u8 = 8;

/// Draws the page's groups.
pub fn show(
    ui: &mut egui::Ui,
    theme: &Palette,
    audio: &mut AudioPanel<'_>,
    actions: &mut Vec<Action>,
) {
    // The list is read when the page opens, so a device plugged in since
    // the start is there to pick (P-18).
    if audio.can_capture && page_opened(ui) {
        actions.push(Action::RefreshAudioDevices);
    }
    form::group(ui, theme, "Input", |group| {
        let (icon, word, colour) = if audio.live && audio.playing {
            (Icon::Check, "Hearing music", theme.success)
        } else if audio.live {
            (Icon::Info, "Listening, no music", theme.text_muted)
        } else if audio.can_capture {
            (Icon::Warning, "No input", theme.warning)
        } else {
            (Icon::Info, "Synthetic", theme.text_muted)
        };
        let mut row = Row::new(INPUT)
            .status(icon, word, colour)
            .description(audio.source);
        if audio.can_capture && !audio.live {
            row = row.note(
                "Nothing in the picture reacts until an input opens.",
                theme.warning,
            );
        }
        // The default input is a microphone on most computers, and music
        // played on the same computer does not reach it.
        let own_sound = audio.live
            && !audio.playing
            && !loopback_chosen(audio)
            && audio
                .devices
                .iter()
                .any(|device| device.kind == DeviceKind::Loopback);
        if own_sound {
            row = row.note(
                "Playing music on this computer? Choose \u{201c}What this computer plays\u{201d}.",
                theme.text,
            );
        }
        // And music from a mixer or the room is not what the computer plays.
        if audio.live && !audio.playing && loopback_chosen(audio) {
            row = row.note(
                "Music from a mixer or a microphone? Choose that input here.",
                theme.text,
            );
        }
        group.row(row, |ui| {
            ui.add_enabled_ui(audio.can_capture, |ui| {
                if widgets::icon_button(ui, theme, Icon::Refresh, "List the audio devices again")
                    .clicked()
                {
                    actions.push(Action::RefreshAudioDevices);
                }
                let choices = input_choices(audio);
                let options: Vec<(DeviceChoice, &str)> = choices
                    .iter()
                    .map(|(choice, label)| (choice.clone(), label.as_str()))
                    .collect();
                let mut chosen = audio.choice.clone();
                let width = ui.available_width().min(PICKER_WIDTH);
                if widgets::select(
                    ui,
                    "audio-input",
                    "Audio input",
                    &mut chosen,
                    &options,
                    width,
                )
                .changed()
                {
                    actions.push(Action::SelectAudioInput(chosen));
                }
            });
        });
    });
    form::group(ui, theme, "Channels and timing", |group| {
        group.row(
            Row::new(CHANNELS).description(
                "Which inputs of the device are heard. A pair on an eight-channel interface \
                 is not diluted by the six that are silent. Remembered for this device.",
            ),
            |ui| {
                ui.add_enabled_ui(audio.can_capture, |ui| {
                    let choices = channel_choices();
                    let options: Vec<(ChannelPick, &str)> = choices
                        .iter()
                        .map(|(pick, label)| (*pick, label.as_str()))
                        .collect();
                    let mut chosen = audio.channels;
                    let width = ui.available_width().min(PICKER_WIDTH);
                    if widgets::select(ui, "audio-channels", CHANNELS, &mut chosen, &options, width)
                        .changed()
                    {
                        actions.push(Action::SetAudioChannels(chosen));
                    }
                });
            },
        );
        group.row(
            Row::new(SYNC).description(
                "Delays what scenes hear, for a PA that is late or a capture chain that adds \
                 latency, so the picture lands with the sound. Remembered for this device.",
            ),
            |ui| {
                let mut millis = *audio.delay * 1000.0;
                let slider = form::slider(
                    ui,
                    theme,
                    SYNC,
                    &mut millis,
                    0.0..=MAX_DELAY * 1000.0,
                    0.0,
                    (" ms", 0),
                );
                if slider.changed() {
                    *audio.delay = millis / 1000.0;
                    actions.push(Action::SetAudioDelay(millis / 1000.0));
                }
            },
        );
    });
    form::group(ui, theme, "Response", |group| {
        group.row(
            Row::new(REACTIVITY)
                .description("How strongly scenes answer the input level. 1.00 is as heard."),
            |ui| {
                if form::slider(ui, theme, REACTIVITY, audio.reactivity, GAIN, 1.0, ("", 2))
                    .changed()
                {
                    actions.push(Action::SetReactivity(*audio.reactivity));
                }
            },
        );
        group.row(
            Row::new(SPEED).description("How fast the audio-driven clocks run. 1.00 is normal."),
            |ui| {
                if form::slider(ui, theme, SPEED, audio.speed, GAIN, 1.0, ("", 2)).changed() {
                    actions.push(Action::SetAudioSpeed(*audio.speed));
                }
            },
        );
        let clock = match (audio.tempo_source, audio.midi_bpm) {
            (TempoSource::MidiClock, Some(bpm)) => {
                format!("Following a MIDI clock at {bpm:.1} BPM.")
            }
            (TempoSource::MidiClock, None) => {
                "No MIDI clock is arriving; the tempo is heard in the audio meanwhile.".to_string()
            }
            (TempoSource::Audio, Some(bpm)) => {
                format!("A MIDI clock at {bpm:.1} BPM is arriving; choose it to follow it.")
            }
            (TempoSource::Audio, None) => {
                "Audio or tap: heard in the music, or tapped. A mixer or sequencer that sends MIDI clock can set the beat instead.".to_string()
            }
        };
        group.row(Row::new(TEMPO_SOURCE).description(&clock), |ui| {
            let options = TempoSource::ALL.map(|source| (source, source.label()));
            let mut chosen = audio.tempo_source;
            let width = ui.available_width().min(PICKER_WIDTH);
            if widgets::select(
                ui,
                "tempo-source",
                TEMPO_SOURCE,
                &mut chosen,
                &options,
                width,
            )
            .changed()
            {
                actions.push(Action::SetTempoSource(chosen));
            }
        });
        group.row(
            Row::new(TEMPO_READING).description(
                "Music that pulses at 87 can also be felt at 174. Automatic picks the one a \
                 person would tap; the others lean to the faster or slower reading when the \
                 music supports both. Slower can halve other music (124 BPM house reads as \
                 62), faster can double it (90 BPM hip hop reads as 180). Tap tempo and a \
                 MIDI clock still win.",
            ),
            |ui| {
                let options = TempoReading::ALL.map(|reading| (reading, reading.label()));
                let mut chosen = audio.tempo_reading;
                let width = ui.available_width().min(PICKER_WIDTH);
                if widgets::select(
                    ui,
                    "tempo-reading",
                    TEMPO_READING,
                    &mut chosen,
                    &options,
                    width,
                )
                .changed()
                {
                    actions.push(Action::SetTempoReading(chosen));
                }
            },
        );
        let tempo = if audio.bpm > 0.0 {
            format!("{:.1} BPM", audio.bpm)
        } else {
            "No tempo yet".to_string()
        };
        group.row(
            Row::new(TEMPO)
                .status(Icon::Audio, &tempo, theme.text_muted)
                .description(if audio.live {
                    "Tap along with the beat, or press T."
                } else {
                    "Tap tempo needs a live audio input."
                }),
            |ui| {
                let tap = ui
                    .add_enabled_ui(audio.live, |ui| widgets::button(ui, theme, None, "Tap"))
                    .inner;
                if tap.clicked() {
                    actions.push(Action::TapTempo);
                }
            },
        );
    });
    super::band_window::show(ui, theme, audio, actions);
    levels(ui, theme, audio, actions);
    moments(ui, theme, audio, actions);
}

/// The group that shapes levels and hits (D1230).
fn levels(
    ui: &mut egui::Ui,
    theme: &Palette,
    audio: &mut AudioPanel<'_>,
    actions: &mut Vec<Action>,
) {
    let before = *audio.response;
    let plain = Response::default();
    let response = &mut *audio.response;
    form::group(ui, theme, "Levels and hits", |group| {
        group.row(
            Row::new(ROOM).description(
                "What a microphone hears when no music plays: hiss, and people talking \
                 across the room. Ignored, only loud sound or a steady beat counts as \
                 music. Ignore more is for a noisy crowd; React to it is for music with no beat.",
            ),
            |ui| {
                let options = RoomNoise::ALL.map(|room| (room, room.label()));
                let width = ui.available_width().min(PICKER_WIDTH);
                widgets::select(ui, "room-noise", ROOM, &mut response.room, &options, width);
            },
        );
        for ((name, about), gain) in BANDS.into_iter().zip(&mut response.bands) {
            group.row(Row::new(name).description(about), |ui| {
                form::slider(ui, theme, name, gain, Response::GAIN, 1.0, ("", 2));
            });
        }
        for (name, about, value, range, default) in [
            (
                RISE,
                "How long a level takes to come up. Longer is smoother and later.",
                &mut response.rise,
                Response::RISE,
                plain.rise,
            ),
            (
                FALL,
                "How long a level takes to come down after a beat.",
                &mut response.fall,
                Response::FALL,
                plain.fall,
            ),
            (
                HIT_FADE,
                "How long a flash on a hit lasts.",
                &mut response.hit_fade,
                Response::HIT_FADE,
                plain.hit_fade,
            ),
        ] {
            group.row(Row::new(name).description(about), |ui| {
                form::slider(ui, theme, name, value, range, default, (" s", 2));
            });
        }
        group.row(
            Row::new(CONTRAST).description(
                "How much calmer a breakdown looks than the drop after it. At 0 every part \
                 of a song is brought up to the same level.",
            ),
            |ui| {
                form::slider(
                    ui,
                    theme,
                    CONTRAST,
                    &mut response.contrast,
                    0.0..=1.0,
                    plain.contrast,
                    ("", 2),
                );
            },
        );
    });
    if *response != before {
        actions.push(Action::SetAudioResponse(*response));
    }
}

/// The group that says how readily a moment in the music is called.
fn moments(ui: &mut egui::Ui, theme: &Palette, audio: &AudioPanel<'_>, actions: &mut Vec<Action>) {
    let options = Sensitivity::ALL.map(|level| (level, level.label()));
    form::group(ui, theme, "Moments in the music", |group| {
        group.row(
            Row::new(DROPS).description(
                "A breakdown is the bass falling away, a drop is its return. Controls and \
                 playlist cues can react to both.",
            ),
            |ui| {
                let mut chosen = audio.drops;
                let width = ui.available_width().min(PICKER_WIDTH);
                if widgets::select(ui, "drops", DROPS, &mut chosen, &options, width).changed() {
                    actions.push(Action::SetDropSensitivity(chosen));
                }
            },
        );
        group.row(
            Row::new(SONGS).description(
                "A new song is a gap in the sound or a new tempo. Only big ones listens for \
                 gaps alone. A mix that keeps one tempo with no gap is not heard.",
            ),
            |ui| {
                let mut chosen = audio.songs;
                let width = ui.available_width().min(PICKER_WIDTH);
                if widgets::select(ui, "songs", SONGS, &mut chosen, &options, width).changed() {
                    actions.push(Action::SetSongSensitivity(chosen));
                }
            },
        );
    });
}

/// Whether the page was not drawn on the frame before: it has just opened.
fn page_opened(ui: &egui::Ui) -> bool {
    let id = egui::Id::unique("audio-page-last-drawn");
    let now = ui.ctx().cumulative_frame_nr();
    let before = ui.ctx().data_mut(|data| data.get_temp::<u64>(id));
    ui.ctx().data_mut(|data| data.insert_temp(id, now));
    before.is_none_or(|last| last + 1 < now)
}

/// The channel picker's entries: every channel mixed, each channel, each
/// pair.
fn channel_choices() -> Vec<(ChannelPick, String)> {
    let mut entries = vec![(ChannelPick::All, "All channels, mixed".to_string())];
    for n in 0..CHANNEL_CHOICES {
        entries.push((ChannelPick::One(n), format!("Input {}", n + 1)));
    }
    for n in (0..CHANNEL_CHOICES).step_by(2) {
        entries.push((ChannelPick::Pair(n), format!("Inputs {}-{}", n + 1, n + 2)));
    }
    entries
}

/// The entries of the picker: the defaults, then every device found.
fn input_choices(audio: &AudioPanel<'_>) -> Vec<(DeviceChoice, String)> {
    let mut entries = vec![(DeviceChoice::DefaultInput, "Default input".to_string())];
    if audio
        .devices
        .iter()
        .any(|device| device.kind == DeviceKind::Loopback)
    {
        entries.push((
            DeviceChoice::DefaultLoopback,
            "What this computer plays".to_string(),
        ));
    }
    for device in audio.devices {
        entries.push((DeviceChoice::ById(device.id.clone()), device.name.clone()));
    }
    // A saved choice whose device is unplugged still shows, by its id.
    if !entries.iter().any(|(choice, _)| choice == audio.choice) {
        entries.push((
            audio.choice.clone(),
            choice_label(audio.choice, audio.devices),
        ));
    }
    entries
}

/// Whether the chosen device is one of the computer's own outputs.
fn loopback_chosen(audio: &AudioPanel<'_>) -> bool {
    match audio.choice {
        DeviceChoice::DefaultInput => false,
        DeviceChoice::DefaultLoopback => true,
        DeviceChoice::ById(id) => audio
            .devices
            .iter()
            .any(|device| device.id == *id && device.kind == DeviceKind::Loopback),
    }
}

/// The picker's closed text: what is chosen, by name where known.
fn choice_label(choice: &DeviceChoice, devices: &[DeviceInfo]) -> String {
    match choice {
        DeviceChoice::DefaultInput => "Default input".to_string(),
        DeviceChoice::DefaultLoopback => "What this computer plays".to_string(),
        DeviceChoice::ById(id) => devices
            .iter()
            .find(|device| device.id == *id)
            .map_or_else(|| id.clone(), |device| device.name.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn device(id: &str, name: &str) -> DeviceInfo {
        DeviceInfo {
            id: id.to_string(),
            name: name.to_string(),
            kind: DeviceKind::Input,
            is_default: false,
        }
    }

    #[test]
    fn the_picker_names_the_chosen_device() -> Result<()> {
        let devices = [device("a", "Line In"), device("b", "Mic")];
        assert_eq!(
            choice_label(&DeviceChoice::ById("b".to_string()), &devices),
            "Mic",
            "a known id shows its name"
        );
        assert_eq!(
            choice_label(&DeviceChoice::ById("gone".to_string()), &devices),
            "gone",
            "an unknown id shows itself"
        );
        assert_eq!(
            choice_label(&DeviceChoice::DefaultInput, &devices),
            "Default input",
            "default"
        );
        Ok(())
    }
}

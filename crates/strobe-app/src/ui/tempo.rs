// ============================================================================
// Module:       strobe_app::ui::tempo
// Description:  The tempo's controls: the Tempo group in Settings > Audio, and
//               the BPM readout in the transport strip with its panel.
//
// Dependencies: egui; strobe-audio (the BPM range); super::{audio, form, model,
//               settings, theme, widgets}; crate::audio
// ============================================================================

//! Where the beat comes from, and how to change it (D1364).
//!
//! The tempo has four sources: the music (Auto), the operator's taps (Tap), a
//! number (Manual) and a MIDI clock. Both places draw the same switch, so the
//! choice made in the middle of a set is the one Settings shows. The BPM in
//! the transport strip is the way in on stage: it says which source is in
//! force and opens a panel that stays open while it is tapped.
//!
//! The widgets push actions; the app owns the tempo.

use super::form::{self, Row};
use super::model::{Action, AudioPanel, Model};
use super::settings::SettingsPage;
use super::theme::{self, SPACE_SM, SPACE_XS};
use super::widgets;
use crate::audio::{TempoSource, TempoStep};
use crate::icon::Icon;
use crate::palette::Palette;
use egui::{Align, CornerRadius, Layout, Rect, Sense, Ui, Vec2};
use strobe_audio::{BPM_DEFAULT, BPM_MAX, BPM_MIN, TempoReading};

/// The source row's title, also its entry in Settings' search.
pub const SOURCE: &str = "Tempo source";
/// The held number's title.
pub const BPM: &str = "Manual BPM";
/// The tap row's title.
pub const TAP: &str = "Tap tempo";
/// The rounding row's title.
pub const ROUND: &str = "Round to whole BPM";
/// The tempo reading row's title (P-25).
pub const READING: &str = "Half or double time";

/// The step row's title.
pub const ADJUST: &str = "Adjust BPM";

/// The widest the reading picker gets, in points.
const PICKER_WIDTH: f32 = 240.0;
/// The panel's width, in points.
const PANEL_WIDTH: f32 = 264.0;
/// The size of the panel's BPM, in points.
const PANEL_BPM: f32 = 28.0;

/// The word over the BPM: which source is in force.
fn caption(source: TempoSource) -> &'static str {
    match source {
        TempoSource::Auto => "AUTO",
        TempoSource::Tap => "TAP",
        TempoSource::Manual => "MANUAL",
        TempoSource::MidiClock => "MIDI",
    }
}

/// The source's icon.
fn icon(source: TempoSource) -> Icon {
    match source {
        TempoSource::Auto => Icon::Audio,
        TempoSource::Tap => Icon::Tap,
        TempoSource::Manual => Icon::Controls,
        TempoSource::MidiClock => Icon::Mapping,
    }
}

/// What a source does, for its tooltip.
fn about(source: TempoSource) -> &'static str {
    match source {
        TempoSource::Auto => "Follow the music",
        TempoSource::Tap => "Hold the tempo you tap",
        TempoSource::Manual => "Hold the BPM you set",
        TempoSource::MidiClock => "Follow a MIDI clock from a mixer or sequencer",
    }
}

/// The switch between the sources.
fn switch(
    ui: &mut Ui,
    theme: &Palette,
    id: &str,
    source: TempoSource,
    cell: f32,
    actions: &mut Vec<Action>,
) {
    let segments = TempoSource::ALL.map(|source| (icon(source), source.label(), about(source)));
    let active = TempoSource::ALL
        .iter()
        .position(|other| *other == source)
        .unwrap_or(0);
    if let Some(chosen) = widgets::segmented(ui, theme, id, &segments, active, cell)
        && let Some(source) = TempoSource::ALL.get(chosen)
    {
        actions.push(Action::SetTempoSource(*source));
    }
}

/// The steps from the tempo there is: slower, faster, half, double.
fn steps(ui: &mut Ui, theme: &Palette, enabled: bool, actions: &mut Vec<Action>) {
    ui.add_enabled_ui(enabled, |ui| {
        for (label, tip, step) in [
            ("-1", "1 BPM slower", TempoStep::Slower),
            ("+1", "1 BPM faster", TempoStep::Faster),
            ("\u{f7}2", "Half the tempo", TempoStep::Halve),
            ("\u{d7}2", "Double the tempo", TempoStep::Double),
        ] {
            if widgets::button(ui, theme, None, label)
                .on_hover_text(tip)
                .clicked()
            {
                actions.push(Action::StepTempo(step));
            }
        }
    });
}

/// Tap, and beat one.
fn taps(ui: &mut Ui, theme: &Palette, live: bool, actions: &mut Vec<Action>) {
    ui.add_enabled_ui(live, |ui| {
        if widgets::button(ui, theme, Some(Icon::Tap), "Tap")
            .on_hover_text("Tap on the beat (T)")
            .clicked()
        {
            actions.push(Action::TapTempo);
        }
        if widgets::button(ui, theme, Some(Icon::BeatOne), "Beat one")
            .on_hover_text("Press on the first beat of a bar to line the bars up")
            .clicked()
        {
            actions.push(Action::StepTempo(TempoStep::BeatOne));
        }
    });
}

/// The BPM in words: a number, or that there is none yet.
fn reading(audio: &AudioPanel<'_>) -> String {
    if audio.bpm > 0.0 {
        format!("{:.1} BPM", audio.bpm)
    } else {
        "No tempo yet".to_string()
    }
}

/// The Tempo group of Settings > Audio.
pub fn group(ui: &mut Ui, theme: &Palette, audio: &AudioPanel<'_>, actions: &mut Vec<Action>) {
    form::group(ui, theme, "Tempo", |group| {
        let now = reading(audio);
        let missing_clock =
            audio.tempo_source == TempoSource::MidiClock && audio.midi_bpm.is_none();
        let mut row = Row::new(SOURCE)
            .icon(Icon::Tempo)
            .status(icon(audio.tempo_source), &now, theme.text_muted)
            .description(about(audio.tempo_source));
        if missing_clock {
            row = row.note(
                "No MIDI clock yet. Following the music until one arrives.",
                theme.warning,
            );
        }
        // Under the words, where the switch has room for its own.
        group.row(row.stacked(), |ui| {
            // The cell only decides whether the words fit beside the icons.
            let cell = ui.available_width() / TempoSource::ALL.len() as f32;
            switch(ui, theme, "tempo-source", audio.tempo_source, cell, actions);
        });
        group.row(
            Row::new(BPM)
                .icon(Icon::Controls)
                .description("Drag, or click to type. Switches to Manual."),
            |ui| {
                let mut bpm = audio.manual_bpm;
                if form::slider(
                    ui,
                    theme,
                    BPM,
                    &mut bpm,
                    BPM_MIN..=BPM_MAX,
                    BPM_DEFAULT,
                    ("", 1),
                )
                .changed()
                {
                    actions.push(Action::SetManualTempo(bpm));
                }
            },
        );
        group.row(
            Row::new(ADJUST)
                .icon(Icon::Plus)
                .description("From the current tempo."),
            |ui| {
                // The column fills from the right; the steps read left to
                // right.
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let known = audio.bpm > 0.0 || audio.tempo_source == TempoSource::Manual;
                    steps(ui, theme, known, actions);
                });
            },
        );
        group.row(
            Row::new(TAP).icon(Icon::Tap).description(if audio.live {
                "Two taps set the tempo; more make it steadier."
            } else {
                "Needs a live audio input."
            }),
            |ui| {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    taps(ui, theme, audio.live, actions);
                });
            },
        );
        let mut round = audio.round_taps;
        if group
            .toggle(
                Row::new(ROUND)
                    .icon(Icon::Check)
                    .description("For tapped tempos. Most tracks are made at a whole BPM."),
                &mut round,
            )
            .changed()
        {
            actions.push(Action::SetRoundTaps(round));
        }
        group.row(
            Row::new(READING)
                .icon(Icon::Audio)
                .description("In Auto, for music that fits two tempos, like 87 and 174."),
            |ui| {
                let options = TempoReading::ALL.map(|reading| (reading, reading.label()));
                let mut chosen = audio.tempo_reading;
                let width = ui.available_width().min(PICKER_WIDTH);
                if widgets::select(ui, "tempo-reading", READING, &mut chosen, &options, width)
                    .changed()
                {
                    actions.push(Action::SetTempoReading(chosen));
                }
            },
        );
    });
}

/// Room for the longest caption, "MANUAL", in points, so the strip does not
/// shift when the source changes.
const CAPTION: f32 = 46.0;

/// The width [`readout`] takes for `bpm`.
pub fn readout_width(ui: &Ui, theme: &Palette, bpm: &str, font: &egui::FontId) -> f32 {
    let number = ui
        .painter()
        .layout_no_wrap(bpm.to_owned(), font.clone(), theme::rgb(theme.text))
        .size()
        .x;
    number.max(CAPTION) + SPACE_SM * 2.0
}

/// The BPM in the transport strip: the source over the number, and a click
/// opens the panel.
pub fn readout(
    ui: &mut Ui,
    theme: &Palette,
    model: &mut Model<'_>,
    bpm: &str,
    font: egui::FontId,
    width: f32,
    actions: &mut Vec<Action>,
) {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, theme::TRANSPORT_BUTTON), Sense::click());
    let radius = CornerRadius::same(theme::radius());
    let fill = widgets::hover_fill(
        ui,
        response.id,
        response.hovered(),
        theme.panel,
        theme.hover,
    );
    ui.painter().rect_filled(rect, radius, fill);
    let source = model.audio.tempo_source;
    let by_hand = match source {
        TempoSource::Auto => theme.text_muted,
        TempoSource::Tap | TempoSource::Manual | TempoSource::MidiClock => theme.accent,
    };
    let right = rect.right() - SPACE_SM;
    let top = ui.painter().text(
        egui::pos2(right, rect.top()),
        egui::Align2::RIGHT_TOP,
        caption(source),
        theme::caption_font(),
        theme::rgb(by_hand),
    );
    ui.painter().text(
        egui::pos2(right, top.bottom()),
        egui::Align2::RIGHT_TOP,
        bpm,
        font,
        theme::rgb(theme.text),
    );
    widgets::accessible(ui, &response, egui::Role::Button, "Tempo", None, radius);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = super::help::hovered(response, "Tempo: follow the music, tap it, or set it");
    widgets::button_panel(&response, |ui| panel(ui, theme, model, actions));
}

/// The panel under the readout.
fn panel(ui: &mut Ui, theme: &Palette, model: &mut Model<'_>, actions: &mut Vec<Action>) {
    ui.set_width(PANEL_WIDTH);
    super::cache::spacing(ui, Vec2::new(SPACE_SM, SPACE_SM), None);
    ui.add_space(SPACE_XS);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(PANEL_WIDTH, PANEL_BPM), Sense::hover());
    number(ui, theme, &model.audio, rect);
    switch(
        ui,
        theme,
        "tempo-panel-source",
        model.audio.tempo_source,
        0.0,
        actions,
    );
    ui.horizontal(|ui| {
        let known = model.audio.bpm > 0.0 || model.audio.tempo_source == TempoSource::Manual;
        steps(ui, theme, known, actions);
    });
    ui.horizontal(|ui| taps(ui, theme, model.audio.live, actions));
    if !model.audio.live {
        ui.label(
            egui::RichText::new("Needs a live audio input.")
                .font(theme::description_font())
                .color(theme::rgb(theme.text_muted)),
        );
    }
    if widgets::text_button(ui, Some(Icon::Settings), "Tempo settings").clicked() {
        model.ui.open_settings(SettingsPage::Audio);
        form::reveal(SOURCE);
        ui.close();
    }
}

/// The panel's large BPM, its source beside it.
fn number(ui: &Ui, theme: &Palette, audio: &AudioPanel<'_>, rect: Rect) {
    let text = if audio.bpm > 0.0 {
        format!("{:.1}", audio.bpm)
    } else {
        "--".to_string()
    };
    let drawn = ui.painter().text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::new(PANEL_BPM, egui::FontFamily::Proportional),
        theme::rgb(theme.text),
    );
    ui.painter().text(
        egui::pos2(drawn.right() + SPACE_SM, rect.center().y),
        egui::Align2::LEFT_CENTER,
        about(audio.tempo_source),
        theme::description_font(),
        theme::rgb(theme.text_muted),
    );
}

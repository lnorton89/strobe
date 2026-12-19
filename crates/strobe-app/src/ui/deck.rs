// ============================================================================
// Module:       strobe_app::ui::deck
// Description:  The staged deck in Perform (U-32): the staged scene's picture
//               under the live one, with a fader that mixes it into the
//               output, a Take, and an Eject.
//
// Dependencies: egui; super::{model, theme, widgets, guard}, crate::{icon, palette}
// ============================================================================

//! The second live slot's strip (D974).
//!
//! It is drawn under the live preview in PLAY only while a scene is staged,
//! so a Perform screen with nothing staged is the screen it always was. The
//! picture is the staged scene's own output texture (as the browser's
//! preview card shows it); the words say what is not yet on the output and
//! how far the fader has brought it in. The fader and Take act on the
//! output; Eject throws the staged scene away.

use super::model::{Action, Model};
use super::theme::{self, SPACE_MD, SPACE_SM, SPACE_XS};
use super::widgets;
use crate::icon::Icon;
use crate::palette::Palette;
use egui::{CornerRadius, Sense, Stroke, Ui, Vec2};

/// The strip's height, picture included.
pub const HEIGHT: f32 = 104.0;

/// The live picture's least height with the strip under it.
const MIN_LIVE: f32 = 120.0;

/// What the fader's end says it is: the live scene.
const LIVE_END: &str = "LIVE";

/// What the fader's other end says it is.
const STAGED_END: &str = "STAGED";

/// The strip, when a scene is staged. A bottom panel of the surface, so the
/// live preview takes what it leaves.
pub fn show(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let Some(staged) = model.scene_preview else {
        return;
    };
    // Too short a surface keeps the live picture and leaves the strip out.
    if ui.available_height() < HEIGHT + MIN_LIVE {
        return;
    }
    let deck = model.deck;
    egui::Panel::bottom("deck")
        .exact_size(HEIGHT)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(theme::rgb(theme.raised))
                .stroke(Stroke::new(1.0, theme::rgb(theme.info)))
                .corner_radius(CornerRadius::same(theme::RADIUS_LG))
                .inner_margin(theme::margin(SPACE_SM)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let height = HEIGHT - SPACE_SM * 2.0 - 2.0;
                let width = height * staged.image.aspect.clamp(0.5, 3.0);
                let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(2), theme::rgb(theme.app));
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 1.0), egui::pos2(1.0, 0.0));
                ui.painter().image(
                    staged.image.texture,
                    rect,
                    uv,
                    egui::Color32::from_white_alpha(255),
                );
                ui.add_space(SPACE_XS);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        widgets::chip(ui, "STAGED", theme.info, theme.text_on_accent);
                        ui.label(egui::RichText::new(staged.name).strong());
                    });
                    ui.label(
                        egui::RichText::new(status_line(&deck))
                            .small()
                            .color(theme::rgb(theme.text_muted)),
                    );
                    ui.add_space(SPACE_XS);
                    fader_row(ui, model, theme, actions, staged.index);
                });
            });
        });
}

/// What the strip says about the staged scene and the output.
fn status_line(deck: &super::model::DeckPanel) -> &'static str {
    if deck.mix >= 1.0 && deck.playlist {
        "Held over the playlist, which keeps running. Move the fader back to return to it."
    } else if deck.mix >= 1.0 {
        "Taken."
    } else if deck.taking {
        "Taking..."
    } else if deck.mix > 0.0 {
        "Part of it is on the output."
    } else if deck.can_mix {
        "Staged. The output is unchanged until you move the fader or Take."
    } else {
        deck.reason
    }
}

/// The fader and the verbs beside it.
fn fader_row(
    ui: &mut Ui,
    model: &mut Model<'_>,
    theme: &Palette,
    actions: &mut Vec<Action>,
    index: usize,
) {
    let deck = model.deck;
    // The end labels go first when the strip is narrow.
    let labelled = ui.available_width() >= 460.0;
    ui.horizontal(|ui| {
        if labelled {
            ui.label(
                egui::RichText::new(LIVE_END)
                    .size(10.5)
                    .strong()
                    .color(theme::rgb(theme.text_muted)),
            );
        }
        let mut value = deck.mix;
        ui.spacing_mut().slider_width = (ui.available_width() - 240.0).clamp(40.0, 360.0);
        let response = ui
            .add_enabled(
                deck.can_mix && !deck.taking,
                egui::Slider::new(&mut value, 0.0..=1.0).show_value(false),
            )
            .on_hover_text("Mix the staged scene into the output. Full is a take.")
            .on_disabled_hover_text(if deck.taking { "Taking" } else { deck.reason });
        widgets::describe_slider(
            &response,
            deck.can_mix,
            "Mix the next scene",
            f64::from(value),
        );
        if response.changed() {
            actions.push(Action::DeckMix(value));
        }
        if labelled {
            ui.label(
                egui::RichText::new(STAGED_END)
                    .size(10.5)
                    .strong()
                    .color(theme::rgb(theme.text_muted)),
            );
        }
        ui.add_space(SPACE_MD);
        let take = ui.add_enabled_ui(!deck.taking, |ui| {
            widgets::primary_button(ui, theme, "Take")
        });
        if take
            .inner
            .on_hover_text(if deck.playlist && !deck.can_mix {
                "Load it now. This stops the playlist."
            } else if deck.playlist {
                "Mix it in over the manual change length and hold it over the playlist, which keeps running"
            } else {
                "Mix it in over the manual change length and make it live"
            })
            .clicked()
        {
            if deck.playlist && !deck.can_mix {
                super::guard::load(model, actions, index);
            } else {
                actions.push(Action::DeckTake);
            }
        }
        let mut pointed = deck.controls_staged;
        if ui
            .checkbox(&mut pointed, "Controls")
            .on_hover_text(
                "Show the staged scene's controls in the Controls pane. Mappings and macros \
                 stay on the live scene until it is taken.",
            )
            .changed()
        {
            actions.push(Action::DeckControls(pointed));
        }
        if widgets::button(ui, theme, Some(Icon::Close), "Eject")
            .on_hover_text("Throw the staged scene away. The output is unchanged.")
            .clicked()
        {
            actions.push(Action::ClosePreview);
        }
    });
}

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
//! It is drawn along the bottom of the main view, whichever view that is,
//! only while a scene is staged (D1153): part of a staged scene can be on
//! the output, and the way to finish or undo that must not depend on the
//! page. With nothing staged every view is the view it always was. The
//! picture is the staged scene's own output texture; the words say what is not yet on the output and
//! how far the fader has brought it in. The blend mode (D1325) is picked at
//! the end of the name's line, or in the fader's own line in a short window. The fader and Take act on the
//! output; Eject throws the staged scene away.

use super::model::{Action, Model};
use super::theme::{self, SPACE_MD, SPACE_SM, SPACE_XS};
use super::widgets;
use crate::deck::DeckMode;
use crate::icon::Icon;
use crate::palette::Palette;
use egui::{CornerRadius, Sense, Stroke, Ui, Vec2};

/// The strip's height, picture included.
pub const HEIGHT: f32 = 104.0;

/// The strip's height without its picture and words, in a short window.
const SHORT_HEIGHT: f32 = 48.0;

/// The main view's least height with the whole strip under it: a window
/// that leaves less gets the short one.
const MIN_MAIN: f32 = 200.0;

/// The main view's least height with the short strip under it.
const MIN_LIVE: f32 = 120.0;

/// Below this width the strip leaves its picture out, so the fader and the
/// verbs keep their room.
const WITH_PICTURE: f32 = 560.0;

/// Below this width Eject is its icon alone.
const WITH_WORDS: f32 = 400.0;

/// The mode picker's width, which its longest label fits.
const MODE_WIDTH: f32 = 116.0;

/// Below this width the short strip leaves the mode picker out: the fader and
/// the verbs come first.
const SHORT_WITH_MODE: f32 = 520.0;

/// What the fader's end says it is: the live scene.
const LIVE_END: &str = "LIVE";

/// What the fader's other end says it is.
const STAGED_END: &str = "STAGED";

/// The strip, when a scene is staged. A bottom panel of the surface, so the
/// main view takes what it leaves. A short window gets the fader and the
/// verbs alone.
pub fn show(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let Some(staged) = model.scene_preview else {
        return;
    };
    let room = ui.available_height();
    let short = room < HEIGHT + MIN_MAIN;
    // Too short a surface even for that keeps the main view.
    if short && room < SHORT_HEIGHT + MIN_LIVE {
        return;
    }
    let pictured = !short && ui.available_width() >= WITH_PICTURE;
    let deck = model.deck;
    egui::Panel::bottom("deck")
        .exact_size(if short { SHORT_HEIGHT } else { HEIGHT })
        .resizable(false)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(theme::rgb(theme.raised))
                .stroke(Stroke::new(1.0, theme::rgb(theme.info)))
                .corner_radius(CornerRadius::same(theme::radius_lg()))
                .inner_margin(theme::margin(SPACE_SM)),
        )
        .show(ui, |ui| {
            if short {
                let picker = ui.available_width() >= SHORT_WITH_MODE;
                fader_row(ui, model, theme, actions, staged.index, picker);
                return;
            }
            ui.horizontal(|ui| {
                if pictured {
                    picture(ui, theme, staged.image);
                    ui.add_space(SPACE_XS);
                }
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            mode_picker(ui, &deck, actions);
                            // The chip and the name take what is left, the
                            // name cut short.
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    let (fill, ink) = (theme.info, theme.text_on_accent);
                                    widgets::chip(ui, "STAGED", fill, ink);
                                    let name = egui::RichText::new(staged.name).strong();
                                    ui.add(egui::Label::new(name).truncate());
                                },
                            );
                        });
                    });
                    // One line, or it would push the fader out of the strip.
                    let status = egui::RichText::new(status_line(&deck))
                        .small()
                        .color(theme::rgb(theme.text_muted));
                    ui.add(egui::Label::new(status).truncate());
                    ui.add_space(SPACE_XS);
                    fader_row(ui, model, theme, actions, staged.index, false);
                });
            });
        });
}

/// How the staged scene is laid over the live one (D1325). Off while a Take
/// runs, as the fader is.
fn mode_picker(ui: &mut Ui, deck: &super::model::DeckPanel, actions: &mut Vec<Action>) {
    let options = DeckMode::ALL.map(|mode| (mode, mode.label()));
    let mut chosen = deck.mode;
    let response = ui
        .add_enabled_ui(!deck.taking, |ui| {
            widgets::select(
                ui,
                "deck-mode",
                "Blend mode",
                &mut chosen,
                &options,
                MODE_WIDTH,
            )
        })
        .inner
        .on_hover_text(mode_hint(deck.mode))
        .on_disabled_hover_text("Taking");
    if response.changed() && chosen != deck.mode {
        actions.push(Action::DeckMode(chosen));
    }
}

/// What the mode does to the picture.
const fn mode_hint(mode: DeckMode) -> &'static str {
    match mode {
        DeckMode::Mix => "Mix: from the live scene to the staged one",
        DeckMode::Screen => "Screen: the staged scene lightens the live one",
        DeckMode::Add => "Add: the staged scene's light on top of the live one's",
        DeckMode::Multiply => "Multiply: the staged scene darkens and tints the live one",
        DeckMode::Mask => "Mask: the live scene shows where the staged one is bright",
    }
}

/// The staged scene's own output, at the strip's height.
fn picture(ui: &mut Ui, theme: &Palette, image: super::model::Preview) {
    let height = HEIGHT - SPACE_SM * 2.0 - 2.0;
    let width = height * image.aspect.clamp(0.5, 3.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(2), theme::rgb(theme.app));
    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 1.0), egui::pos2(1.0, 0.0));
    ui.painter().image(
        image.texture,
        rect,
        uv,
        egui::Color32::from_white_alpha(255),
    );
}

/// What the strip says about the staged scene and the output.
fn status_line(deck: &super::model::DeckPanel) -> &'static str {
    let layered = deck.mode != DeckMode::Mix;
    if deck.taking {
        "Taking..."
    } else if deck.held {
        "Held over the playlist, which keeps running. Move the fader back to return to it."
    } else if deck.mix >= 1.0 && layered {
        "Laid over the live scene. Take leaves the staged scene alone on the output."
    } else if deck.mix >= 1.0 {
        "All of it is on the output. Take makes it the live scene."
    } else if deck.mix > 0.0 {
        "Part of it is on the output."
    } else if deck.can_mix {
        "Staged. The output is unchanged until you move the fader or Take."
    } else {
        deck.reason
    }
}

/// The fader and the verbs beside it, after the mode picker when `picker`.
fn fader_row(
    ui: &mut Ui,
    model: &mut Model<'_>,
    theme: &Palette,
    actions: &mut Vec<Action>,
    index: usize,
    picker: bool,
) {
    let deck = model.deck;
    let room = ui.available_width() - if picker { MODE_WIDTH + SPACE_MD } else { 0.0 };
    // The end labels go first when the strip is narrow.
    let labelled = room >= 460.0;
    let worded = room >= WITH_WORDS;
    ui.horizontal(|ui| {
        if picker {
            mode_picker(ui, &deck, actions);
            ui.add_space(SPACE_XS);
        }
        if labelled {
            ui.label(
                egui::RichText::new(LIVE_END)
                    .size(10.5)
                    .strong()
                    .color(theme::rgb(theme.text_muted)),
            );
        }
        // What the rest of the row takes: the staged end's label, the
        // gap, Take, Controls and Eject, which is its icon when narrow.
        let verbs = match (labelled, worded) {
            (true, _) => 330.0,
            (false, true) => 270.0,
            (false, false) => 225.0,
        };
        let mut value = deck.mix;
        ui.spacing_mut().slider_width = (ui.available_width() - verbs).clamp(40.0, 360.0);
        let response = ui
            .add_enabled(
                deck.can_mix && !deck.taking,
                egui::Slider::new(&mut value, 0.0..=1.0).show_value(false),
            )
            .on_hover_text(if deck.mode == DeckMode::Mix {
                "Mix the staged scene into the output. Full is a take."
            } else {
                "How much of the staged scene is laid over the live one"
            })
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
        const EJECT: &str = "Eject: throw the staged scene away. The live scene stays.";
        let eject = if worded {
            widgets::button(ui, theme, Some(Icon::Close), "Eject").on_hover_text(EJECT)
        } else {
            widgets::icon_button(ui, theme, Icon::Close, EJECT)
        };
        if eject.clicked() {
            actions.push(Action::ClosePreview);
        }
    });
}

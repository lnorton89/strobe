// ============================================================================
// Module:       strobe_app::ui::presets
// Description:  The preset row of the side panel's Presets tab (recall a
//               preset, save the controls as one, rename) and the fav row
//               under the preview: eight slots for scene + preset pairs.
//
// Dependencies: egui; super::{model, theme, widgets}, crate::icon
// ============================================================================

//! Presets and fav slots (D176, D283).
//!
//! ```text
//! FAV     [1] [2] [3] [ ] [ ] [ ] [ ] [ ]
//! PRESETS 3            (a card: one row per preset, the active one marked,
//!   Slow Burn    x      with its delete cross)
//!   Strobe hit
//! SAVE THE CONTROLS    (a card: the name, Save or Replace, Rename)
//! ```
//!
//! The fav row is the top of the side panel's Presets tab (D283). Under it
//! the presets are a card of rows, and saving is a card of its own (D484):
//! the list was a dropdown repeating the rows under it, beside a bare
//! "save as..." field.
//!
//! A **preset** is the scene's control values under a name, kept in the
//! scene folder. Choosing one in the list recalls it at once (the values are
//! written as targets, so smoothed controls ease to them). *Save* captures
//! the controls as the name typed, replacing a preset of that name.
//!
//! A **fav slot** holds a scene and optionally one of its presets. A filled
//! slot recalls it with a click (loading the scene first if it is not the
//! one playing); an empty one stores the playing scene and its active preset.
//! Right-click a slot to store into it or to clear it. The same slots are
//! reachable from MIDI, OSC and the macro strip.
//!
//! Empty and filled slots look different (D478): an empty one is a faint
//! outline whose number turns into a plus under the pointer; a filled one
//! is a raised tile with its number and a band of its scene's identity
//! colour, outlined in the accent while its scene plays. Eight identical
//! buttons said nothing about which held anything.
//!
//! The pane only asks: every action goes back to the app, which owns the
//! files and the scene.

use super::model::{Action, Model};
use super::theme::{self, SPACE_SM, SPACE_XS};
use super::widgets;
use crate::icon::Icon;
use crate::palette::Palette;
use egui::{CornerRadius, Sense, Stroke, StrokeKind, Ui};

/// The active preset's delete cross: the first click arms it and says
/// so, the second deletes the file (P-07). Returns whether it is armed, for
/// the line that says so.
pub fn delete_button(
    ui: &mut Ui,
    model: &mut Model<'_>,
    theme: &Palette,
    actions: &mut Vec<Action>,
    active: &str,
) -> bool {
    let panel = &mut model.remote;
    let scene = panel.scene_name;
    let armed = armed_for(panel.ui.delete_armed.as_ref(), scene, Some(active));
    let tip = if armed {
        "Click again to delete this preset's file"
    } else {
        "Delete this preset's file (asks for a second click)"
    };
    if widgets::icon_button(ui, theme, Icon::Close, tip).clicked() {
        if armed {
            actions.push(Action::DeletePreset(active.to_string()));
            panel.ui.delete_armed = None;
        } else {
            panel.ui.delete_armed = Some((scene.map(str::to_string), active.to_string()));
        }
    }
    armed_for(panel.ui.delete_armed.as_ref(), scene, Some(active))
}

/// Whether `armed` is the delete of preset `active` of `scene`.
fn armed_for(
    armed: Option<&(Option<String>, String)>,
    scene: Option<&str>,
    active: Option<&str>,
) -> bool {
    armed.is_some_and(|(armed_scene, preset)| {
        armed_scene.as_deref() == scene && Some(preset.as_str()) == active
    })
}

/// Forgets an armed delete once its preset is no longer the active one, or
/// another scene is playing: a fav slot that brings in another scene's
/// preset of the same name must not leave its file one click from gone.
pub fn disarm_unless(model: &mut Model<'_>, active: Option<&str>) {
    let panel = &mut model.remote;
    if !armed_for(panel.ui.delete_armed.as_ref(), panel.scene_name, active) {
        panel.ui.delete_armed = None;
    }
}

/// Saving: the name, Save (Replace when the name is taken), and Rename for
/// the active preset.
pub fn save_row(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let panel = &mut model.remote;
    let names = panel.presets;
    let active = panel.active_preset;
    ui.horizontal(|ui| {
        let can_rename = active.is_some();
        let save_room = if can_rename { 140.0 } else { 72.0 };
        let width = (ui.available_width() - save_room - SPACE_SM).max(60.0);
        let field = &mut panel.ui.preset_name;
        super::form::field(ui, theme, "Preset name", field, "A name for the look", width);
        let name = field.trim().to_string();
        let usable = strobe_scene::preset::valid_name(&name);
        // Saving over an existing name says so before it happens (P-07).
        let existing = names.iter().find(|n| n.eq_ignore_ascii_case(&name));
        let (label, tip) = match existing {
            Some(existing) => (
                "Replace",
                format!("Replace the preset \"{existing}\" with the controls as they are now"),
            ),
            None => (
                "Save",
                "Save the controls as a new preset of this scene".to_string(),
            ),
        };
        let save = ui
            .add_enabled_ui(usable, |ui| {
                widgets::button(ui, theme, None, label).on_hover_text(tip)
            })
            .inner;
        if save.clicked() {
            actions.push(Action::SavePreset(name.clone()));
        }
        if let Some(active) = active {
            let can = usable && existing.is_none_or(|e| e.eq_ignore_ascii_case(active))
                && name != active;
            let rename = ui
                .add_enabled_ui(can, |ui| {
                    widgets::button(ui, theme, None, "Rename").on_hover_text(format!(
                        "Rename \"{active}\" to the name typed here; fav slots that recall it follow"
                    ))
                })
                .inner;
            if rename.clicked() {
                actions.push(Action::RenamePreset {
                    from: active.to_string(),
                    to: name,
                });
            }
        }
    });
}

/// Draws the fav row: eight slots sized to share the width, so the row is
/// one line at every panel width.
pub fn fav_row(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let panel = &mut model.remote;
    let mut recall = None;
    ui.horizontal(|ui| {
        // Tight: eight slots and their label must fit the narrowest drawer
        // on one line, so the slots never land under the tab bar.
        super::cache::spacing_x(ui, SPACE_XS);
        ui.add_sized(
            [FAV_LABEL, 18.0],
            egui::Label::new(
                egui::RichText::new("FAV")
                    .size(10.0)
                    .strong()
                    .color(theme::rgb(theme.text_muted)),
            ),
        );
        let slots = strobe_scene::preset::FAV_SLOTS;
        let slot_width = ((ui.available_width() - SPACE_XS * (slots as f32 - 1.0)) / slots as f32)
            .clamp(14.0, 40.0);
        for slot in 0..slots {
            let fav = panel.remote.favs.get(slot);
            let filled = fav.is_some();
            let here = fav.is_some_and(|f| Some(f.scene.as_str()) == panel.scene_name);
            let band = fav.map(|f| widgets::scene_colour(theme, &f.scene));
            let response = slot_tile(ui, theme, slot, slot_width, band, here);
            // Formatted only while it shows (D800).
            let response = super::help::tooltip_with(response, || match fav {
                Some(f) => format!(
                    "Slot {}: {}{}. Click to recall. Right-click to store here or clear.",
                    slot + 1,
                    f.scene,
                    f.preset
                        .as_deref()
                        .map_or_else(String::new, |p| format!(" with preset {p}"))
                ),
                None => format!(
                    "Slot {} is empty. Click to store the playing scene here.",
                    slot + 1
                ),
            });
            if response.clicked() {
                panel.ui.fav_armed = None;
                if filled {
                    // Through the guard: a slot of another scene would end
                    // a running playlist (U-16).
                    recall = Some(slot);
                } else {
                    actions.push(Action::StoreFav(slot));
                }
            }
            let armed = panel.ui.fav_armed;
            let ui_state = &mut *panel.ui;
            widgets::context_menu(&response, |ui| {
                let label = if armed == Some(slot) {
                    "Press again to replace what is in this slot"
                } else {
                    "Store the playing scene here"
                };
                if widgets::menu_item(ui, None, label, true).clicked() {
                    // A filled slot asks first: its scene is somebody's
                    // look for the night (U-31).
                    match store_step(filled, armed, slot) {
                        StoreStep::Store => {
                            ui_state.fav_armed = None;
                            actions.push(Action::StoreFav(slot));
                            ui.close();
                        }
                        StoreStep::Ask => ui_state.fav_armed = Some(slot),
                    }
                }
                if filled && widgets::menu_item(ui, None, "Clear this slot", true).clicked() {
                    ui_state.fav_armed = None;
                    actions.push(Action::ClearFav(slot));
                    ui.close();
                }
            });
        }
    });
    if let Some(slot) = recall {
        super::guard::recall_fav(model, actions, slot);
    }
}

/// What pressing "store here" on a slot does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StoreStep {
    /// Store now.
    Store,
    /// Say what it would replace, and wait for a second press.
    Ask,
}

/// An empty slot stores at once; a filled one asks, and stores on the
/// second press of the same slot (U-31, D927).
fn store_step(filled: bool, armed: Option<usize>, slot: usize) -> StoreStep {
    if !filled || armed == Some(slot) {
        StoreStep::Store
    } else {
        StoreStep::Ask
    }
}

/// The fav row's label column.
const FAV_LABEL: f32 = 28.0;

/// One fav slot, `width` wide: an outline with its number when empty (a
/// plus under the pointer), a raised tile with a band of its scene's
/// colour (`band`) when filled, outlined in the accent while its scene
/// plays (`here`).
fn slot_tile(
    ui: &mut Ui,
    theme: &Palette,
    slot: usize,
    width: f32,
    band: Option<crate::color::Rgb>,
    here: bool,
) -> egui::Response {
    const HEIGHT: f32 = 24.0;
    const BAND: f32 = 3.0;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, HEIGHT), Sense::click());
    // The digit is the slot's own text, so a frame formats nothing for it
    // (D800); past the table it is made as before.
    const DIGITS: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
    let number: std::borrow::Cow<'static, str> = DIGITS
        .get(slot)
        .map_or_else(|| (slot + 1).to_string().into(), |digit| (*digit).into());
    let radius = CornerRadius::same(theme::radius());
    // Said as what it is, not as a bare digit (U-10).
    let filled = band.is_some();
    widgets::describe_with(
        &response,
        egui::Role::Button,
        ui.is_enabled(),
        || {
            if filled {
                format!("Favourite {number}")
            } else {
                format!("Empty favourite {number}")
            }
        },
        None,
    );
    widgets::focus_ring(ui, &response, radius);
    let hovered = response.hovered();
    let painter = ui.painter();
    let (fill, stroke, text, words) = match band {
        Some(_) => (
            widgets::hover_fill(ui, response.id, hovered, theme.raised, theme.panel),
            if here {
                Stroke::new(1.5, theme::rgb(theme.accent))
            } else {
                Stroke::new(1.0, theme::rgb(theme.border_strong))
            },
            theme.text,
            &*number,
        ),
        None => (
            widgets::hover_fill(ui, response.id, hovered, theme.panel, theme.raised),
            Stroke::new(1.0, theme::rgb(theme.border)),
            if hovered {
                theme.text_muted
            } else {
                theme.text_faint
            },
            if hovered { "+" } else { &*number },
        ),
    };
    painter.rect_filled(rect, radius, fill);
    if let Some(band) = band {
        let strip = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.bottom() - BAND),
            rect.right_bottom(),
        );
        painter.rect_filled(
            strip,
            CornerRadius {
                nw: 0,
                ne: 0,
                sw: theme::radius(),
                se: theme::radius(),
            },
            theme::rgb(band),
        );
    }
    painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
    painter.text(
        rect.center() - egui::vec2(0.0, if band.is_some() { 1.0 } else { 0.0 }),
        egui::Align2::CENTER_CENTER,
        words,
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
        theme::rgb(text),
    );
    widgets::focus_ring(ui, &response, radius);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filled_fav_slot_asks_before_it_is_overwritten() {
        assert_eq!(store_step(false, None, 2), StoreStep::Store, "empty");
        assert_eq!(store_step(true, None, 2), StoreStep::Ask, "first press");
        assert_eq!(store_step(true, Some(1), 2), StoreStep::Ask, "another slot");
        assert_eq!(store_step(true, Some(2), 2), StoreStep::Store, "second");
    }

    #[test]
    fn an_armed_delete_is_for_one_preset_of_one_scene() {
        let armed = (Some("aurora".to_string()), "Default".to_string());
        assert!(
            armed_for(Some(&armed), Some("aurora"), Some("Default")),
            "the second click on the same preset deletes it"
        );
        assert!(
            !armed_for(Some(&armed), Some("tunnel"), Some("Default")),
            "another scene's Default is not armed"
        );
        assert!(
            !armed_for(Some(&armed), Some("aurora"), Some("Peak")),
            "nor another preset"
        );
        assert!(
            !armed_for(None, Some("aurora"), Some("Default")),
            "nothing armed"
        );
    }
}

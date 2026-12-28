// ============================================================================
// Module:       strobe_app::ui::palettes
// Description:  The palette picker in the output controls: the palette in
//               force, the list to choose from as swatches, and saving one
//               taken from a picture.
//
// Dependencies: egui; super::{controls, form, model, theme, widgets},
//               crate::colour_palettes
// ============================================================================

//! The palette picker (D1270).
//!
//! ```text
//! Palette   Ember ▇▇▇▇▇  v     the one in force; a click opens the list
//!   None        Ember  ▇▇▇▇▇
//!   Deep water  Dusk   ▇▇▇▇▇
//! [From a picture...]  [Edit...]  [Delete]
//! ```
//!
//! It is the first row of the output controls' Palette group, above the
//! amount, which is a meta control like the others and drawn as one. The
//! list opens in place rather than in a popup, so palettes can be tried one
//! after another while the output is watched. While it is on screen a
//! picture dropped on the window is taken for its colours instead of being
//! put behind `syn_Media`.
//!
//! *Edit...* opens the chosen palette's colours as a draft, and the output is
//! drawn in the draft while it is on screen (D1347).
//!
//! The picker only asks: [`Panel::asked`] goes back to the app, which owns
//! the session, the file and the worker that reads pictures.

use super::controls::{self, Scale};
use super::model::Action;
use super::theme::{self, SPACE_SM, SPACE_XS};
use super::{form, icon as icons, widgets};
use crate::colour_palettes::{Act, Draft, Palettes};
use crate::icon::Icon;
use crate::palette::Palette;
use egui::{CornerRadius, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2};
use strobe_scene::palette::{self, Rgb8};

/// What the picker draws and what it asks for.
pub struct Panel<'a> {
    /// The palettes and the picker's state.
    pub palettes: &'a mut Palettes,
    /// The palette the output is in, by name.
    pub chosen: Option<&'a str>,
    /// A file dialog is open, so Browse waits.
    pub picking: bool,
    /// What was asked this frame.
    pub asked: Option<Action>,
}

/// The least width of a palette in the list: room for its name.
const CELL: f32 = 116.0;

/// The height of the colours over a palette's name in the list.
const STRIP: f32 = 12.0;

fn colour([r, g, b]: Rgb8) -> egui::Color32 {
    theme::rgb(crate::color::Rgb { r, g, b })
}

/// `colours` side by side over `rect`, outlined so one the colour of the
/// panel still reads.
fn strip(ui: &Ui, theme: &Palette, rect: Rect, colours: &[Rgb8]) {
    let each = rect.width() / colours.len().max(1) as f32;
    for (index, one) in colours.iter().enumerate() {
        let left = rect.left() + each * index as f32;
        let at = Rect::from_min_max(pos2(left, rect.top()), pos2(left + each, rect.bottom()));
        ui.painter()
            .rect_filled(at, CornerRadius::ZERO, colour(*one));
    }
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0, theme::rgb(theme.border)),
        StrokeKind::Outside,
    );
}

/// `text` in `rect`, cut with an ellipsis, on its vertical middle.
fn words(ui: &Ui, rect: Rect, text: &str, colour: egui::Color32) {
    let galley = egui::WidgetText::from(egui::RichText::new(text).color(colour)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        rect.width().max(0.0),
        egui::TextStyle::Body,
    );
    let at = pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, colour);
}

/// The picker: the row, and the list under it while it is open.
pub fn show(ui: &mut Ui, theme: &Palette, panel: &mut Panel<'_>, scale: Scale) {
    row(ui, theme, panel, scale);
    if panel.palettes.open {
        panel.palettes.on_screen = true;
        list(ui, theme, panel);
        footer(ui, theme, panel);
        draft(ui, theme, panel);
        ui.add_space(SPACE_XS);
    }
}

/// The row that says which palette the output is in and opens the list.
fn row(ui: &mut Ui, theme: &Palette, panel: &mut Panel<'_>, scale: Scale) {
    const LABEL: &str = "Palette";
    /// Where the palette's name starts, past the label.
    const NAME_AT: f32 = 72.0;
    /// The widest the colours get.
    const COLOURS: f32 = 90.0;
    let height = scale.bar_height(theme::density());
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    let radius = CornerRadius::same(theme::radius());
    let fill = widgets::hover_fill(
        ui,
        response.id,
        response.hovered(),
        theme.raised,
        theme.hover,
    );
    ui.painter().rect_filled(rect, radius, fill);
    let open = panel.palettes.open;
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            pos2(rect.right() - 14.0, rect.center().y),
            Vec2::splat(icons::DISCLOSURE),
        ),
        if open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        },
        theme::rgb(theme.text_faint),
    );
    let inner = rect.shrink2(Vec2::new(SPACE_SM, 0.0));
    words(ui, inner, LABEL, theme::rgb(theme.text));
    let found = panel
        .chosen
        .and_then(|name| panel.palettes.library().find(name));
    let mut end = rect.right() - 26.0;
    if let Some(palette) = found {
        let width = ((rect.width() - NAME_AT) * 0.4).clamp(0.0, COLOURS);
        let at = Rect::from_center_size(
            pos2(end - width / 2.0, rect.center().y),
            Vec2::new(width, height - 12.0),
        );
        strip(ui, theme, at, palette.colours());
        end = at.left() - SPACE_SM;
    }
    let name_at = Rect::from_min_max(
        pos2(rect.left() + NAME_AT, rect.top()),
        pos2(end.max(rect.left() + NAME_AT), rect.bottom()),
    );
    match (panel.chosen, found) {
        (None, _) => words(ui, name_at, "None", theme::rgb(theme.text_muted)),
        (Some(_), Some(palette)) => {
            words(ui, name_at, palette.name(), theme::rgb(theme.text_muted));
        }
        // The scene or cue names one that is not here: it is drawn with
        // none, and the row says so rather than reading as chosen.
        (Some(name), None) => words(
            ui,
            name_at,
            &format!("\"{name}\" not found"),
            theme::rgb(theme.warning),
        ),
    }
    widgets::describe_with(
        &response,
        egui::Role::Button,
        ui.is_enabled(),
        || format!("{LABEL}: {}", panel.chosen.unwrap_or("none")),
        Some(open),
    );
    widgets::focus_ring(ui, &response, radius);
    if response.clicked() {
        panel.palettes.open = !open;
        panel.palettes.deleting = None;
    }
    super::help::hovered(
        response,
        "Draws the whole output in a few chosen colours, by how bright the picture is",
    );
    ui.add_space(SPACE_XS);
}

/// None and every palette, as many to a line as fit.
fn list(ui: &mut Ui, theme: &Palette, panel: &mut Panel<'_>) {
    let width = ui.available_width();
    let count = panel.palettes.library().all().len() + 1;
    let per = (((width + SPACE_XS) / (CELL + SPACE_XS)).floor() as usize).clamp(1, count);
    let cell = ((width - SPACE_XS * (per as f32 - 1.0)) / per as f32).max(0.0);
    let mut asked = None;
    for line in (0..count).step_by(per) {
        ui.horizontal_top(|ui| {
            let item = Vec2::new(SPACE_XS, SPACE_XS);
            ui.spacing_mut().item_spacing = item;
            for index in line..(line + per).min(count) {
                let one = index
                    .checked_sub(1)
                    .and_then(|index| panel.palettes.library().all().get(index));
                let (name, colours) = one.map_or(("None", &[][..]), |p| (p.name(), p.colours()));
                let chosen = match (one, panel.chosen) {
                    (None, None) => true,
                    (Some(one), Some(now)) => palette::same_name(one.name(), now),
                    (None, Some(_)) | (Some(_), None) => false,
                };
                if entry(ui, theme, cell, name, colours, chosen) {
                    asked = Some(Act::Choose(one.map(|p| p.name().to_string())));
                }
            }
        });
    }
    if let Some(act) = asked {
        panel.asked = Some(Action::Palette(act));
    }
}

/// One palette in the list: its colours over its name, outlined when it is
/// the one in force. Returns whether it was chosen.
fn entry(
    ui: &mut Ui,
    theme: &Palette,
    width: f32,
    name: &str,
    colours: &[Rgb8],
    chosen: bool,
) -> bool {
    /// The name's line under the colours.
    const NAME: f32 = 20.0;
    let size = Vec2::new(width, STRIP + NAME + SPACE_XS * 2.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let radius = CornerRadius::same(theme::radius());
    let id = response.id;
    let fill = widgets::selection_fill(ui, theme, id, chosen, response.hovered(), theme.raised);
    ui.painter().rect_filled(rect, radius, fill);
    if chosen {
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, theme::rgb(theme.accent)),
            StrokeKind::Inside,
        );
    }
    let inner = rect.shrink(SPACE_XS + 1.0);
    let (over, under) = inner.split_top_bottom_at_y(inner.top() + STRIP);
    if colours.is_empty() {
        ui.painter().hline(
            over.x_range(),
            over.center().y,
            Stroke::new(1.0, theme::rgb(theme.border)),
        );
    } else {
        strip(ui, theme, over, colours);
    }
    words(ui, under, name, theme::rgb(theme.text));
    widgets::accessible(
        ui,
        &response,
        egui::Role::Button,
        name,
        Some(chosen),
        radius,
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// Taking a palette from a picture, and deleting the chosen one if it is
/// the operator's own.
fn footer(ui: &mut Ui, theme: &Palette, panel: &mut Panel<'_>) {
    let own = panel
        .chosen
        .and_then(|name| panel.palettes.library().find(name))
        .map(|palette| palette.name().to_string())
        .filter(|name| !panel.palettes.library().is_built_in(name));
    let reading = panel.palettes.reading();
    ui.horizontal_wrapped(|ui| {
        let from = ui
            .add_enabled_ui(!panel.picking && !reading, |ui| {
                let label = if reading {
                    "Reading the picture..."
                } else {
                    "From a picture..."
                };
                widgets::button(ui, theme, Some(Icon::Folder), label)
            })
            .inner;
        if super::help::hovered(
            from,
            "Take five colours from a PNG or JPEG. Dropping one on this window does the same",
        )
        .clicked()
        {
            panel.asked = Some(Action::Browse(crate::picker::Purpose::PalettePicture));
        }
        if let Some(name) = panel
            .chosen
            .filter(|name| panel.palettes.library().find(name).is_some())
        {
            let edit = widgets::button(ui, theme, None, "Edit...");
            if super::help::hovered(
                edit,
                "Change its colours, seen on the output as you do. A built-in one is copied",
            )
            .clicked()
            {
                panel.asked = Some(Action::Palette(Act::Edit(name.to_string())));
            }
        }
        if let Some(name) = own {
            let armed = panel.palettes.deleting.as_deref() == Some(name.as_str());
            let label = if armed { "Click to delete" } else { "Delete" };
            let delete = widgets::button(ui, theme, Some(Icon::Close), label);
            if super::help::hovered(delete, "Delete this palette (asks for a second click)")
                .clicked()
            {
                if armed {
                    panel.asked = Some(Action::Palette(Act::Delete(name)));
                } else {
                    panel.palettes.deleting = Some(name);
                }
            }
        }
    });
}

/// The colours just taken from a picture or being changed, their name, Save
/// and Discard.
fn draft(ui: &mut Ui, theme: &Palette, panel: &mut Panel<'_>) {
    let Some(mut draft) = panel.palettes.draft.take() else {
        return;
    };
    let library = panel.palettes.library();
    // Why it cannot be saved, or what saving will do, said before the click.
    let (usable, note) = if !palette::valid_name(&draft.name) {
        (false, Some("Give it a name to save it."))
    } else if library.is_built_in(&draft.name) {
        (false, Some("A built-in palette has that name."))
    } else if library.find(&draft.name).is_some() {
        (true, Some("Saving replaces your palette of that name."))
    } else {
        (true, None)
    };
    ui.add_space(SPACE_XS);
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), STRIP * 2.0), Sense::hover());
    strip(ui, theme, rect.shrink(1.0), &draft.colours);
    ui.add_space(SPACE_XS);
    colours(ui, theme, &mut draft);
    ui.add_space(SPACE_XS);
    let width = ui.available_width();
    form::field(
        ui,
        theme,
        "Palette name",
        &mut draft.name,
        "A name for these colours",
        width,
    );
    if let Some(note) = note {
        ui.label(
            egui::RichText::new(note)
                .small()
                .color(theme::rgb(theme.text_muted)),
        );
    }
    let mut discard = false;
    ui.horizontal(|ui| {
        let save = ui
            .add_enabled_ui(usable, |ui| {
                widgets::button(ui, theme, None, "Save and use")
            })
            .inner;
        if save.clicked() {
            panel.asked = Some(Action::Palette(Act::SaveDraft));
        }
        discard = widgets::button(ui, theme, None, "Discard").clicked();
    });
    if !discard {
        panel.palettes.draft = Some(draft);
    }
}

/// A swatch for each of the draft's colours, which opens a colour picker,
/// with a cross to take it out, and a plus while there is room for one more.
/// A change by hand is tried on the output from then on.
fn colours(ui: &mut Ui, theme: &Palette, draft: &mut Draft) {
    const SWATCH: Vec2 = Vec2::new(32.0, 22.0);
    const ROW: f32 = 32.0;
    let count = draft.colours.len();
    let mut gone = None;
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        // As tall as the crosses from the start, or the first swatch sits
        // higher than the rest.
        ui.set_min_height(ROW);
        for (index, one) in draft.colours.iter_mut().enumerate() {
            let before = one.map(|c| f32::from(c) / 255.0);
            let mut rgb = before;
            let response = controls::swatch(ui, theme, &mut rgb, SWATCH);
            widgets::name_control(ui, response.id, format_args!("Colour {}", index + 1));
            if rgb != before {
                *one = rgb.map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8);
                changed = true;
            }
            if count > 1
                && widgets::icon_button(
                    ui,
                    theme,
                    Icon::Close,
                    &format!("Take out colour {}", index + 1),
                )
                .clicked()
            {
                gone = Some(index);
            }
        }
        if count < palette::MAX_COLOURS
            && widgets::icon_button(ui, theme, Icon::Plus, "Add a colour").clicked()
        {
            let last = draft.colours.last().copied().unwrap_or([255; 3]);
            draft.colours.push(last);
            changed = true;
        }
    });
    if let Some(index) = gone {
        draft.colours.remove(index);
        changed = true;
    }
    draft.tried |= changed;
}

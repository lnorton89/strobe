// ============================================================================
// Module:       strobe_app::ui::import
// Description:  The Shadertoy import pane: the file, id or URL with Browse
//               and Import, the result, generating controls for what was
//               imported, its tags, and the browser listener. The "replace
//               this scene?" question is the shell's modal.
//
// Dependencies: egui; super::{form, model, theme, widgets, tags}; crate::{
//               import, picker, workspace}
// ============================================================================

//! The import pane (D110 to D117), in `super::form`'s grammar (UI review
//! step 3, D470).
//!
//! It only edits the model's text field and pushes [`Action`]s; the app owns
//! the worker, the listener and the library. A file can come three ways:
//! typed, chosen with Browse (the system's dialog, run off the frame loop),
//! or dropped anywhere on the window, which the app handles; this pane says
//! "drop it" while a file is being dragged over. The one place it asks a
//! question, whether to replace a scene that is already in the library
//! (D113), it does through the shell's confirmation card ([`super::modal`])
//! rather than a line of buttons that is easy to miss.
//!
//! The scene it last imported can be tagged here, with the same row as the
//! Inspector's, so a fresh import is findable in the library and by
//! Generate without loading it again (D264).
//!
//! Below, **Results** lists what the last import or batch did, shader by
//! shader (D712): the scene's picture once the thumbnail job has rendered
//! it, a chip for converted, already there or refused, and each of the
//! converter's diagnostics with its kind, pass and channel, sentence and
//! advice, so a lossy import says what it lost and what to do.

use super::form::{self, Row};
use super::model::{Action, ImportPanel, Model};
use super::tags;
use super::theme;
use super::widgets::{self, Tone};
use crate::icon::Icon;
use crate::import::{ItemOutcome, ResultItem, Status};
use crate::palette::Palette;
use crate::picker::Purpose;
use crate::workspace::Pane;
use egui::Ui;

/// The import precision row's title (I-10).
const PRECISION: &str = "Half-float buffers";

/// The source row's title.
const SOURCE: &str = "Shader";

/// Draws the pane's contents.
pub fn show(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let closed = widgets::pane_header(ui, theme, Icon::Import, Pane::Import.title(), |_| {});
    if closed {
        model.ui.panes.close(Pane::Import);
    }
    let picking = model.picking;
    egui::ScrollArea::vertical()
        .id_salt("import-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            form::page(
                ui,
                theme,
                "",
                Some("Shadertoy shaders become scenes in your library, ready to play and edit."),
                |ui| {
                    shadertoy(ui, model, theme, picking, actions);
                    results(ui, model, theme);
                    listener(ui, theme, &model.import, actions);
                    ui.add_space(theme::SPACE_LG);
                },
            );
        });
}

/// The Shadertoy group: the source with Browse and Import, the result, and
/// what to do with the scene just imported.
fn shadertoy(
    ui: &mut Ui,
    model: &mut Model<'_>,
    theme: &Palette,
    picking: bool,
    actions: &mut Vec<Action>,
) {
    let mut generate = false;
    form::group(ui, theme, "Shadertoy", |group| {
        let panel = &mut model.import;
        let mut row = Row::new(SOURCE).stacked().description(
            "An exported .json file, or a shader's id or URL to fetch with your API key. Files \
             can also be dropped anywhere on this window: several at once, or a folder of them, \
             are all imported without playing.",
        );
        if panel.drop_hover {
            row = row.note(
                "Drop the exported .json files to import them.",
                theme.accent,
            );
        }
        group.wide_row(row, |ui| {
            let ready = !panel.text.trim().is_empty() && !panel.busy;
            let clicked = ui
                .add_enabled_ui(ready, |ui| widgets::primary_button(ui, theme, "Import"))
                .inner
                .clicked();
            if widgets::browse_button(ui, theme, picking || panel.busy) {
                actions.push(Action::Browse(Purpose::Shadertoy));
            }
            let width = ui.available_size_before_wrap().x;
            let field = form::field(
                ui,
                theme,
                "Shader to import",
                panel.text,
                "file, shader id or URL",
                width,
            );
            let submitted = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (clicked || submitted) && ready {
                actions.push(Action::Import(panel.text.trim().to_string()));
            }
        });
        status(group, theme, panel.status, panel.busy);
        let mut half = model.ui.import_half_precision;
        let precision = Row::new(PRECISION).description(
            "Shadertoy's buffers hold 32-bit floats; Strobe gives a feedback buffer the same, \
             so an accumulator keeps moving and a counter stays exact. Turn this on for a \
             slow machine to keep them at half floats, which is faster and can stall long \
             accumulations. It applies to the imports you make from now on.",
        );
        if group.toggle(precision, &mut half).changed() {
            actions.push(Action::SetImportHalfPrecision(half));
        }
        if panel.imported_playing {
            generate = generate_row(group, theme, panel.generating);
        }
        if let Some(entry) = panel
            .imported
            .and_then(|index| model.library.entries.get(index))
        {
            group.block(|ui| {
                tags::row(
                    ui,
                    theme,
                    tags::Place {
                        scene: &entry.name,
                        named: true,
                        read_only: entry.read_only().then_some(entry.dir.as_path()),
                    },
                    &entry.tags,
                    &mut model.ui.import_tag_draft,
                    |_| {},
                    actions,
                );
            });
        }
    });
    if generate {
        actions.push(Action::GenerateControls);
        // Opened now, so the review the worker ends in is in view.
        model.ui.panes.open(Pane::Inspector);
    }
}

/// "Generate controls" for the scene just imported (U-03, D246): the same
/// worker as the Inspector's button, whose review then shows there. Only
/// while that scene is the one playing, since the worker measures it.
/// Whether it was clicked.
fn generate_row(group: &mut form::Group<'_>, theme: &Palette, generating: bool) -> bool {
    let mut clicked = false;
    let row = Row::new("Generate controls").description(if generating {
        "Measuring it now; the result appears in the Inspector to review."
    } else {
        "Measure the imported scene's literal numbers and write a copy, <name>-auto, with the \
         strongest ones as controls, to review in the Inspector. The import is not changed."
    });
    group.row(row.enabled(!generating), |ui| {
        clicked = widgets::button(ui, theme, Some(Icon::Controls), "Generate").clicked();
    });
    clicked
}

/// The last import's outcome: a line while it works and when it is done, a
/// banner when it warns or fails.
fn status(group: &mut form::Group<'_>, theme: &Palette, status: &Status, busy: bool) {
    let (text, tone) = match status {
        Status::Idle => return,
        Status::Working(text) => (text.as_str(), None),
        Status::Done(text) => (text.as_str(), Some(Tone::Info)),
        Status::Warned(text) => (text.as_str(), Some(Tone::Warning)),
        Status::Failed(text) => (text.as_str(), Some(Tone::Error)),
    };
    group.block(|ui| match tone {
        Some(tone @ (Tone::Warning | Tone::Error)) => {
            widgets::banner(ui, theme, tone, text, |_| {});
        }
        Some(Tone::Info) | None => {
            ui.horizontal_wrapped(|ui| {
                if busy {
                    ui.spinner();
                } else {
                    widgets::status_chip(ui, Icon::Check, "Imported", theme.success);
                }
                ui.label(
                    egui::RichText::new(text)
                        .font(theme::description_font())
                        .color(theme::rgb(theme.text_muted)),
                );
            });
        }
    });
}

/// The width of a result's picture; its height keeps the thumbnail's 16:9.
const RESULT_PICTURE: f32 = 96.0;

/// The last import's or batch's results, one block a shader (D712).
fn results(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette) {
    if model.import.results.is_empty() {
        return;
    }
    model.ui.thumbs.pump(ui.ctx());
    let thumbs = &mut model.ui.thumbs;
    // A batch can hold hundreds; laying them all out each frame costs an
    // old laptop frames. The rest are in the log.
    const SHOWN: usize = 60;
    let results = model.import.results;
    form::group(ui, theme, "Results", |group| {
        for item in results.iter().take(SHOWN) {
            group.block(|ui| result(ui, theme, thumbs, item));
        }
        if results.len() > SHOWN {
            let more = results.len() - SHOWN;
            group.block(|ui| {
                ui.label(format!("{more} more; the log has every result."));
            });
        }
    });
}

/// One shader's result: its picture, name and chip, then what it lost or
/// why it was refused.
fn result(ui: &mut Ui, theme: &Palette, thumbs: &mut super::thumbs::Thumbs, item: &ResultItem) {
    ui.horizontal_top(|ui| {
        picture(ui, theme, thumbs, item);
        ui.vertical(|ui| {
            let (title, chip) = match &item.outcome {
                ItemOutcome::Waiting => (item.label.as_str(), None),
                ItemOutcome::Converted {
                    title,
                    diagnostics,
                    replaced,
                    ..
                } => (
                    title.as_str(),
                    Some(match diagnostics.len() {
                        0 if *replaced => (Icon::Check, "Replaced".to_string(), theme.success),
                        0 => (Icon::Check, "Converted".to_string(), theme.success),
                        1 => (Icon::Warning, "1 warning".to_string(), theme.warning),
                        n => (Icon::Warning, format!("{n} warnings"), theme.warning),
                    }),
                ),
                ItemOutcome::Already { title, .. } => (
                    title.as_str(),
                    Some((
                        Icon::Info,
                        "Already in library".to_string(),
                        theme.text_muted,
                    )),
                ),
                ItemOutcome::Refused(_) => (
                    item.label.as_str(),
                    Some((Icon::Error, "Refused".to_string(), theme.danger)),
                ),
            };
            ui.horizontal_wrapped(|ui| {
                match chip {
                    Some((icon, text, colour)) => {
                        widgets::status_chip(ui, icon, &text, colour);
                    }
                    None => {
                        ui.spinner();
                    }
                }
                ui.label(
                    egui::RichText::new(title)
                        .font(theme::heading_font())
                        .color(theme::rgb(theme.text)),
                );
            });
            let muted = |ui: &mut Ui, text: &str| {
                ui.label(
                    egui::RichText::new(text)
                        .font(theme::description_font())
                        .color(theme::rgb(theme.text_muted)),
                );
            };
            if !matches!(item.outcome, ItemOutcome::Waiting | ItemOutcome::Refused(_)) {
                muted(ui, &item.label);
            }
            match &item.outcome {
                ItemOutcome::Waiting => muted(ui, "Waiting for the importer."),
                ItemOutcome::Converted {
                    diagnostics,
                    textures_missing,
                    ..
                } => {
                    if *textures_missing > 0 {
                        muted(
                            ui,
                            &format!(
                                "{textures_missing} texture(s) still read black; \
                                 images/pending-assets.json lists them."
                            ),
                        );
                    }
                    for diagnostic in diagnostics {
                        let place = match (&diagnostic.pass, diagnostic.channel) {
                            (Some(pass), Some(channel)) => format!(" · {pass}, channel {channel}"),
                            (Some(pass), None) => format!(" · {pass}"),
                            (None, Some(channel)) => format!(" · channel {channel}"),
                            (None, None) => String::new(),
                        };
                        ui.label(
                            egui::RichText::new(format!("{}{place}", diagnostic.kind.label()))
                                .font(theme::description_font())
                                .color(theme::rgb(theme.warning)),
                        );
                        ui.label(
                            egui::RichText::new(&diagnostic.message)
                                .font(theme::description_font())
                                .color(theme::rgb(theme.text)),
                        );
                        muted(ui, diagnostic.kind.advice());
                    }
                }
                ItemOutcome::Already { .. } => {
                    muted(ui, "Left as it was. Import it on its own to replace it.");
                }
                ItemOutcome::Refused(why) => {
                    ui.label(
                        egui::RichText::new(why)
                            .font(theme::description_font())
                            .color(theme::rgb(theme.danger)),
                    );
                    muted(ui, "Nothing was written.");
                }
            }
        });
    });
}

/// A result's picture: the scene's thumbnail once it is ready, else its
/// colour wash, as the library's cards draw it.
fn picture(ui: &mut Ui, theme: &Palette, thumbs: &mut super::thumbs::Thumbs, item: &ResultItem) {
    let size = egui::vec2(RESULT_PICTURE, RESULT_PICTURE * 9.0 / 16.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let radius = egui::CornerRadius::same(theme::radius());
    let painter = ui.painter_at(rect);
    match item.thumbnail.as_deref().and_then(|path| thumbs.get(path)) {
        Some((texture, image)) => {
            painter.add(
                egui::epaint::RectShape::filled(rect, radius, egui::Color32::from_white_alpha(255))
                    .with_texture(texture, super::browser::cover_uv(rect.size(), image)),
            );
        }
        None => {
            let (first, second) = widgets::scene_colours(theme, &item.label);
            painter.rect_filled(
                rect,
                radius,
                theme::translucent(first.lerp(second, 0.5), 120),
            );
        }
    }
}

fn listener(ui: &mut Ui, theme: &Palette, panel: &ImportPanel<'_>, actions: &mut Vec<Action>) {
    form::group(ui, theme, "Browser userscript", |group| {
        let mut enabled = panel.listener.enabled;
        let mut row = Row::new("Accept shaders from the browser").description(
            "Listens on this computer only. The \"Send to Strobe\" userscript on \
             shadertoy.com posts a shader here with the token below.",
        );
        // The switch already says on or off; a note is for what it cannot
        // say: where it listens, or why it failed.
        if enabled || panel.listener.failed {
            row = row.note(
                panel.listener.state,
                if panel.listener.failed {
                    theme.danger
                } else {
                    theme.text_muted
                },
            );
        }
        if group.toggle(row, &mut enabled).changed() {
            actions.push(Action::SetImportListener(enabled));
        }
        if let Some(token) = panel.listener.token {
            group.wide_row(
                Row::new("Token").description("Paste it into the userscript's settings."),
                |ui| {
                    if widgets::button(ui, theme, Some(Icon::Copy), "Copy").clicked() {
                        ui.ctx().copy_text(token.to_string());
                    }
                    widgets::keycap(ui, theme, token, theme.text);
                },
            );
        }
    });
}

/// What the replace confirmation says, including what a Replace keeps (D919).
const REPLACE_BODY: &str = "This shader is already in the library. Replacing it makes a fresh \
    import. Changes to its shader code and to the controls in scene.json are lost, \
    generated controls saved into it included. Its presets, tags, picture and textures, \
    and files you added, are kept. To keep your changes, copy its folder first. If the \
    import fails, the old scene stays.";

/// The question the replace confirmation asks, for the shell's modal.
pub fn replace_question(model: &Model<'_>) -> Option<super::modal::Confirmation> {
    let title = model.import.replace_title?;
    Some(super::modal::Confirmation {
        title: format!("Replace \"{title}\"?"),
        body: REPLACE_BODY.to_string(),
        confirm: "Replace scene".to_string(),
        cancel: "Keep existing".to_string(),
        other: None,
        destructive: true,
    })
}

#[cfg(test)]
mod tests {
    use super::REPLACE_BODY;
    use anyhow::{Result, ensure};

    #[test]
    fn the_replace_dialog_says_what_is_lost() -> Result<()> {
        ensure!(
            REPLACE_BODY
                .contains("Changes to its shader code and to the controls in scene.json are lost"),
            "the dialog names what a Replace costs: {REPLACE_BODY}"
        );
        Ok(())
    }

    #[test]
    fn the_replace_dialog_says_what_is_kept() -> Result<()> {
        for kept in ["presets", "tags", "picture", "textures"] {
            ensure!(
                REPLACE_BODY.contains(kept),
                "the dialog names {kept}: {REPLACE_BODY}"
            );
        }
        Ok(())
    }
}

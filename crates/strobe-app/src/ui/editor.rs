// ============================================================================
// Module:       strobe_app::ui::editor
// Description:  The Editor pane: the scene's files as tabs, a highlighted
//               code editor, and Save / Save and reload / Revert / Restore,
//               with the compiler's error one click from its line.
//
// Dependencies: egui; crate::editor (documents, highlighting);
//               super::{model, theme, widgets}
// ============================================================================

//! The Editor workspace, drawn (UI_DESIGN section 14, D204).
//!
//! Typing changes nothing on screen; that is the point of the status line
//! ("Unsaved", "Saved, not reloaded", "Error", "Ready"). Save and reload is
//! the one action that reaches the show, and it goes through the same reload
//! the Controls pane's button does, so a scene that fails to compile leaves
//! the last good one playing.
//!
//! Keys while the code has focus: Ctrl+S saves, Ctrl+Enter saves and
//! reloads. Every other shortcut is off while typing (the focus rule in
//! [`crate::commands`]).
//!
//! An error's button goes to its line and, when the compiler gave one, its
//! column. A Save and reload refused because `scene.json` does not parse
//! shows the parser's message here, with its line and column, and nothing
//! reaches the show (D263).
//!
//! A scene of Synesthesia's opens like any other, but its status line says
//! it is read-only and a Copy to my library button leads the row (D271).
//! Save is still there and is refused by the app with the same offer, so
//! edits made before noticing are never lost: the copy carries them.
//!
//! The header (D482) is the scene's name with its state as a status chip
//! beside it, and the actions in order of weight at the right: Save and
//! reload as the one primary button (Copy to my library takes that place
//! on a read-only scene), Save, and a menu with Revert and Restore backup,
//! which throw work away and are not for a quick click. Four buttons of
//! one weight and a status line in small coloured text said neither what
//! the usual action was nor what state the files were in.

use super::model::{Action, Model};
use super::theme::{self, SPACE_SM, SPACE_XS};
use super::widgets::{self, Tone};
use crate::editor::{self, Location, Token, error_location, location_offset};
use crate::icon::Icon;
use crate::palette::Palette;
use crate::workspace::Pane;
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use egui::{Key, Modifiers, Ui};

/// What the Editor keeps between frames that is not a document.
#[derive(Debug, Default)]
pub struct EditorUi {
    /// A line, and a column when known, to put the cursor on, on the next
    /// frame.
    pub goto: Option<(usize, Option<usize>)>,
    /// The last highlight, keyed by the text's hash, so typing re-colours
    /// once per change rather than once per frame.
    cache: Option<(u64, LayoutJob)>,
}

/// Draws the pane.
pub fn show(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let closed = widgets::pane_header(ui, theme, Icon::Editor, Pane::Editor.title(), |_| {});
    if closed {
        model.ui.panes.close(Pane::Editor);
    }
    let playing_dir = model.editor.playing_dir;
    let read_only = model.editor.read_only;
    let failure = model.failure.map(|f| (f.scene, f.summary));
    let Some(doc) = model.editor.doc.as_deref_mut() else {
        // The button goes in the empty state, which takes the rest of the
        // pane: drawn after it, it was below the pane and clipped (D488).
        widgets::empty_state_with(
            ui,
            theme,
            Icon::Editor,
            "Nothing open",
            "Load a scene, then open it here to edit its shader, scene.json and script.",
            |ui| {
                if playing_dir.is_some()
                    && widgets::primary_button(ui, theme, "Open the playing scene").clicked()
                {
                    actions.push(Action::OpenEditor(None));
                }
            },
        );
        return;
    };

    // Keys first, so the code field never sees them.
    let (save, reload) = ui.ctx().input_mut(|input| {
        (
            input.consume_key(Modifiers::COMMAND, Key::S),
            input.consume_key(Modifiers::COMMAND, Key::Enter),
        )
    });
    if reload {
        actions.push(Action::EditorSaveReload);
    } else if save {
        actions.push(Action::EditorSave);
    }

    /// The chip that says the scene being edited is not the one playing.
    const NOT_ON_SCREEN: &str = "Not on screen";
    let on_screen = playing_dir.is_some_and(|dir| dir == doc.dir);
    // The failure, when it is this scene's.
    let error = failure
        .filter(|(scene, _)| *scene == doc.name)
        .map(|(_, summary)| summary);
    let (word, tip, tone) = if read_only {
        (
            "Read-only",
            "One of Synesthesia's scenes. Copy it to your library to save edits.",
            Tone::Warning,
        )
    } else if doc.invalid.is_some() {
        (
            "Not saved",
            "Not saved or reloaded: scene.json does not parse",
            Tone::Error,
        )
    } else if doc.is_dirty() {
        (
            "Unsaved changes",
            "Save writes them; Save and reload also shows them",
            Tone::Warning,
        )
    } else if error.is_some() {
        (
            "Error",
            "The scene on screen is the last one that compiled",
            Tone::Error,
        )
    } else {
        ("Ready", "What is on disk is what plays", Tone::Info)
    };

    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Right to left: the menu at the edge, then Save, then the
            // primary action nearest the name's line of sight.
            let more = widgets::icon_button(
                ui,
                theme,
                Icon::More,
                "More: revert unsaved changes, or restore this file's backup",
            );
            egui::Popup::menu(&more).show(|ui| {
                if widgets::menu_item(ui, Some(Icon::Reset), "Revert unsaved changes", true)
                    .on_hover_text("Throw away what has not been saved")
                    .clicked()
                {
                    actions.push(Action::EditorRevert);
                    ui.close();
                }
                if widgets::menu_item(ui, Some(Icon::Refresh), "Restore backup", true)
                    .on_hover_text(
                        "Put this file's text from before this session's first save back in \
                         the editor (not saved until you save)",
                    )
                    .clicked()
                {
                    actions.push(Action::EditorRestoreBackup);
                    ui.close();
                }
            });
            if widgets::button(ui, theme, None, "Save")
                .on_hover_text("Write the files; the show keeps the scene it has (Ctrl+S)")
                .clicked()
            {
                actions.push(Action::EditorSave);
            }
            let reload_tip = "Write the files and load the scene again (Ctrl+Enter)";
            if read_only {
                if widgets::button(ui, theme, None, "Save and reload")
                    .on_hover_text(reload_tip)
                    .clicked()
                {
                    actions.push(Action::EditorSaveReload);
                }
                if widgets::primary_button(ui, theme, super::tags::COPY_LABEL)
                    .on_hover_text(super::tags::READ_ONLY_HINT)
                    .clicked()
                {
                    actions.push(Action::CopyToLibrary(doc.dir.clone()));
                }
            } else if widgets::primary_button(ui, theme, "Save and reload")
                .on_hover_text(reload_tip)
                .clicked()
            {
                actions.push(Action::EditorSaveReload);
            }
            // The name and its chips get what the actions leave. A chip
            // with no room is left out (the more important status first),
            // and the name gives way to the chips it has room for.
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                const NAME_MIN: f32 = 80.0;
                let gap = ui.spacing().item_spacing.x;
                let room = ui.available_width();
                let status_w = widgets::status_chip_width(ui, word) + gap;
                let screen_w = if on_screen {
                    0.0
                } else {
                    widgets::status_chip_width(ui, NOT_ON_SCREEN) + gap
                };
                let show_status = room >= NAME_MIN + status_w;
                let show_screen = !on_screen && room >= NAME_MIN + status_w + screen_w;
                let chips = if show_status { status_w } else { 0.0 }
                    + if show_screen { screen_w } else { 0.0 };
                let name_w = (room - chips).max(0.0);
                ui.allocate_ui(egui::vec2(name_w, ui.available_height()), |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&doc.name)
                                .font(theme::heading_font())
                                .color(theme::rgb(theme.text)),
                        )
                        .truncate(),
                    );
                });
                if show_status {
                    widgets::status_chip(ui, tone.icon(), word, tone.colour(theme))
                        .on_hover_text(tip);
                }
                if show_screen {
                    widgets::status_chip(ui, Icon::Info, NOT_ON_SCREEN, theme.text_muted)
                        .on_hover_text("This is not the scene the output is playing");
                }
            });
        });
    });
    ui.add_space(SPACE_XS);

    if let Some(invalid) = doc.invalid.clone() {
        location_banner(
            ui,
            theme,
            &invalid.message,
            invalid.at.as_ref(),
            doc,
            model.ui,
        );
    }
    if let Some(summary) = error {
        let location = error_location(summary);
        location_banner(ui, theme, summary, location.as_ref(), doc, model.ui);
    }

    // Tabs.
    let mut selected = doc.active;
    let mut tabs = egui_material3::MaterialTabs::secondary(&mut selected)
        .id_salt("editor-tabs")
        .scrollable()
        // The first tab starts at the card's left edge, over the file name
        // and the code box, not M3's 52 dp scroll inset.
        .edge_padding(0.0);
    for tab in &doc.tabs {
        let label = if tab.is_dirty() {
            format!("{} \u{2022}", tab.file)
        } else {
            tab.file.clone()
        };
        tabs = tabs.tab(label);
    }
    ui.add(tabs);
    if selected != doc.active && selected < doc.tabs.len() {
        doc.active = selected;
    }
    ui.add_space(SPACE_SM);

    let active = doc.active.min(doc.tabs.len().saturating_sub(1));
    let invalid = &mut doc.invalid;
    let Some(tab) = doc.tabs.get_mut(active) else {
        return;
    };
    let glsl = tab.is_glsl();
    let id = egui::Id::unique(("editor-code", doc.dir.as_path(), tab.file.as_str()));
    let editor_ui = &mut model.ui.editor;
    let goto = editor_ui.goto.take();
    let cache = &mut editor_ui.cache;
    // Code is not wrapped: a wrapped line reads as two, and line numbers in
    // errors would stop matching what is seen. The area scrolls sideways.
    let mut layouter = |ui: &Ui, buffer: &dyn egui::TextBuffer, _wrap_width: f32| {
        let mut job = if glsl {
            highlighted(ui, theme, buffer.as_str(), cache)
        } else {
            LayoutJob::simple(
                buffer.as_str().to_owned(),
                egui::TextStyle::Monospace.resolve(ui.style()),
                theme::rgb(theme.text),
                f32::INFINITY,
            )
        };
        job.wrap.max_width = f32::INFINITY;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // The code fills the pane's height rather than stopping at 24
            // rows over an empty card (UI_REVIEW S8).
            let fill = ui.available_height();
            let output = egui::TextEdit::multiline(&mut tab.text)
                .id(id)
                .code_editor()
                .desired_width(f32::INFINITY)
                .desired_rows(24)
                .min_size(egui::vec2(0.0, fill))
                .lock_focus(true)
                .layouter(&mut layouter)
                .show(ui);
            widgets::name_control(ui, output.response.id, &tab.file);
            super::clipboard::mark_code(ui.ctx(), output.response.id);
            if output.response.changed() && tab.file == editor::SCENE_JSON {
                // The refusal was about the text before this edit.
                *invalid = None;
            }
            if let Some((line, column)) = goto {
                let offset = location_offset(&tab.text, line, column);
                let chars = tab.text.get(..offset).map_or(0, |s| s.chars().count());
                let mut state = output.state;
                state
                    .cursor
                    .set_char_range(Some(CCursorRange::one(CCursor::new(chars))));
                state.store(ui.ctx(), output.response.id);
                output.response.request_focus();
            }
        });
}

/// An error banner with a button to its place, when the place is a file
/// the Editor has open.
fn location_banner(
    ui: &mut Ui,
    theme: &Palette,
    message: &str,
    at: Option<&Location>,
    doc: &mut editor::Doc,
    model_ui: &mut super::state::UiState,
) {
    widgets::banner(ui, theme, Tone::Error, message, |ui| {
        if let Some(at) = at
            && let Some(index) = doc.tab_index(&at.file)
            && widgets::button(ui, theme, None, &format!("Go to {}", at.describe())).clicked()
        {
            doc.active = index;
            model_ui.editor.goto = Some((at.line, at.column));
        }
    });
    ui.add_space(SPACE_XS);
}

/// The colour of each kind of token.
fn colour(theme: &Palette, token: Token) -> egui::Color32 {
    theme::rgb(match token {
        Token::Plain => theme.text,
        Token::Comment => theme.text_faint,
        Token::Keyword => theme.accent,
        Token::Number => theme.warning,
        Token::Directive => theme.text_muted,
        Token::Builtin => theme.info,
    })
}

/// `text` coloured as GLSL, reusing the last result when the text, the
/// font and the theme's colours are the same. The job bakes in both, so a
/// theme or density change keyed on the text alone kept the old colours and
/// size until the next keystroke.
fn highlighted(
    ui: &Ui,
    theme: &Palette,
    text: &str,
    cache: &mut Option<(u64, LayoutJob)>,
) -> LayoutJob {
    use std::hash::{Hash, Hasher};
    const TOKENS: [Token; 6] = [
        Token::Plain,
        Token::Comment,
        Token::Keyword,
        Token::Number,
        Token::Directive,
        Token::Builtin,
    ];
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    font.hash(&mut hasher);
    for token in TOKENS {
        colour(theme, token).hash(&mut hasher);
    }
    let key = hasher.finish();
    if let Some((cached, job)) = cache.as_ref()
        && *cached == key
    {
        return job.clone();
    }
    let mut job = LayoutJob::default();
    for (start, end, token) in editor::highlight(text) {
        job.append(
            text.get(start..end).unwrap_or_default(),
            0.0,
            TextFormat::simple(font.clone(), colour(theme, token)),
        );
    }
    *cache = Some((key, job.clone()));
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing;

    /// The colour of the first section of a highlighted job.
    fn first_colour(
        theme: &Palette,
        text: &str,
        cache: &mut Option<(u64, LayoutJob)>,
    ) -> egui::Color32 {
        let ctx = egui::Context::default();
        let mut colour = egui::Color32::TRANSPARENT;
        testing::run(
            &ctx,
            testing::input(egui::vec2(200.0, 100.0), Vec::new()),
            |ui| {
                let job = highlighted(ui, theme, text, cache);
                if let Some(section) = job.sections.first() {
                    colour = section.format.color;
                }
            },
        );
        colour
    }

    #[test]
    fn a_theme_change_recolours_the_code_without_an_edit() {
        let dark = (*theme::palette()).clone();
        let mut light = dark.clone();
        light.text_faint = crate::color::Rgb::new(10, 20, 30);
        let mut cache = None;
        let text = "// a comment\nvoid main() {}";
        let before = first_colour(&dark, text, &mut cache);
        let after = first_colour(&light, text, &mut cache);
        assert_ne!(before, after, "the comment takes the new theme's colour");
        assert_eq!(
            after,
            theme::rgb(light.text_faint),
            "the new theme's comment colour"
        );
    }
}

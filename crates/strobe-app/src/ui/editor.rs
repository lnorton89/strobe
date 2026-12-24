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
//! reloads, Ctrl+Shift+P pins the selection. Every other shortcut is off
//! while typing (the focus rule in [`crate::commands`]).
//!
//! Pinned ranges (D1284) are tinted behind the code and listed as chips
//! above the tabs, each of which jumps to its pin or removes it. The text
//! field's selection is remembered in [`EditorUi`] while the field has
//! focus, so it can still be pinned after a click elsewhere. Pinning
//! changes no file, so a read-only scene's code can be pinned too. Line
//! numbers stand in a gutter left of the code, which scrolls with it up
//! and down but not sideways (D1285).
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
use crate::editor::pins::{Pin, PinId};
use crate::editor::{self, Location, Token, error_location, location_offset};
use crate::icon::Icon;
use crate::palette::Palette;
use crate::workspace::Pane;
use egui::text::{CCursor, CCursorRange, CharIndex, LayoutJob, TextFormat};
use egui::{Key, Modifiers, Ui};
use std::ops::Range;
use std::path::PathBuf;

/// What the Editor keeps between frames that is not a document.
#[derive(Debug, Default)]
pub struct EditorUi {
    /// A line, and a column when known, to put the cursor on, on the next
    /// frame.
    pub goto: Option<(usize, Option<usize>)>,
    /// The last highlight, keyed by the text's hash, so typing re-colours
    /// once per change rather than once per frame.
    cache: Option<(u64, LayoutJob)>,
    /// The last selection the code field had (D1284).
    selection: Option<Selection>,
    /// The gutter's numbers, keyed like `cache` by what they are made of.
    gutter: Option<(u64, LayoutJob)>,
}

/// A selection remembered after the field loses focus.
#[derive(Debug)]
struct Selection {
    dir: PathBuf,
    file: String,
    /// In bytes.
    range: Range<usize>,
    /// What was selected, so that a text changed since is not pinned by
    /// position alone.
    text: String,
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

    doc.sync_pins();

    // Keys first, so the code field never sees them.
    let (pin_key, save, reload) = ui.ctx().input_mut(|input| {
        (
            input.consume_key(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::P),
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

    // Only a selection in the file shown can be pinned: pinning one that is
    // out of sight would surprise.
    let selection = model
        .ui
        .editor
        .selection
        .as_ref()
        .filter(|selection| {
            selection.dir == doc.dir
                && doc.tabs.get(doc.active).is_some_and(|tab| {
                    tab.file == selection.file
                        && tab.text.get(selection.range.clone()) == Some(selection.text.as_str())
                })
        })
        .map(|selection| selection.range.clone());
    let can_pin = selection.is_some();
    let mut pin_now = pin_key;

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
            ui.add_enabled_ui(can_pin, |ui| {
                if widgets::button(ui, theme, None, PIN_LABEL)
                    .on_hover_text("Keep the selected code to refer to (Ctrl+Shift+P)")
                    .on_disabled_hover_text("Select some code first")
                    .clicked()
                {
                    pin_now = true;
                }
            });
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

    if pin_now
        && let Some(range) = selection
        && let Some(file) = doc.tabs.get(doc.active).map(|tab| tab.file.clone())
    {
        doc.pin(&file, range);
    }
    pin_strip(ui, theme, doc, model.ui);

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
    // A chip or a banner may have changed the tab after the last sync.
    let pins = &mut doc.pins;
    let invalid = &mut doc.invalid;
    let dir = &doc.dir;
    let Some(tab) = doc.tabs.get_mut(active) else {
        return;
    };
    let glsl = tab.is_glsl();
    let id = egui::Id::unique(("editor-code", doc.dir.as_path(), tab.file.as_str()));
    let editor_ui = &mut model.ui.editor;
    let goto = editor_ui.goto.take();
    let cache = &mut editor_ui.cache;
    let selection = &mut editor_ui.selection;
    let gutter_cache = &mut editor_ui.gutter;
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
    // The gutter takes the pane's left edge, outside the scroll area, so it
    // does not scroll sideways. Its width follows the line count.
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let lines = 1 + tab.text.bytes().filter(|byte| *byte == b'\n').count();
    let digit = ui.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
    let digits = lines.checked_ilog10().map_or(1, |power| power + 1).max(2);
    #[expect(
        clippy::cast_precision_loss,
        reason = "a line count's digits, far below f32's exact range"
    )]
    let gutter_width = digit * digits as f32 + SPACE_SM;
    let whole = ui.available_rect_before_wrap();
    let gutter = whole.with_max_x(whole.left() + gutter_width);
    let code = whole.with_min_x(gutter.right() + SPACE_XS);

    let builder = egui::UiBuilder::new().max_rect(code);
    let drawn = ui.scope_builder(builder, |ui| {
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // The code fills the pane's height rather than stopping at 24
                // rows over an empty card (UI_REVIEW S8).
                let fill = ui.available_height();
                // The field's fill and the pins' tint go behind the text and
                // its selection, so their places are held before it draws.
                let behind = ui.painter().add(egui::Shape::Noop);
                let fill_colour = ui.visuals().text_edit_bg_color();
                let output = egui::TextEdit::multiline(&mut tab.text)
                    .id(id)
                    .code_editor()
                    .background_color(egui::Color32::TRANSPARENT)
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

                let mut shapes = vec![egui::Shape::rect_filled(
                    output.response.rect,
                    ui.visuals().widgets.inactive.corner_radius,
                    fill_colour,
                )];
                // An edit this frame moved the text under the pins.
                if output.response.changed() {
                    pins.sync(&tab.file, &tab.text);
                }
                for pin in pins.list().iter().filter(|pin| pin.file == tab.file) {
                    tint(&mut shapes, theme, &output.galley, output.galley_pos, pin);
                }
                ui.painter().set(behind, egui::Shape::Vec(shapes));

                if output.response.has_focus()
                    && let Some(cursor) = output.cursor_range
                {
                    remember(selection, dir, tab, cursor);
                }

                if let Some((line, column)) = goto {
                    let offset = location_offset(&tab.text, line, column);
                    let chars = tab.text.get(..offset).map_or(0, |s| s.chars().count());
                    let cursor = CCursor::new(chars);
                    // Setting the cursor moves nothing on screen by itself.
                    let place = output
                        .galley
                        .pos_from_cursor(cursor)
                        .translate(output.galley_pos.to_vec2());
                    ui.scroll_to_rect(place, Some(egui::Align::Center));
                    let mut state = output.state;
                    state.cursor.set_char_range(Some(CCursorRange::one(cursor)));
                    state.store(ui.ctx(), output.response.id);
                    output.response.request_focus();
                }
                output.galley_pos.y
            })
    });

    let top = drawn.inner.inner;
    let view = drawn.inner.inner_rect;
    let numbers = numbers(gutter_cache, lines, &font, theme::rgb(theme.text_faint));
    let numbers = ui.fonts_mut(|fonts| fonts.layout_job(numbers));
    // The numbers are right-aligned, so their job's origin is its right edge.
    ui.painter()
        .with_clip_rect(gutter.with_min_y(view.top()).with_max_y(view.bottom()))
        .galley(
            egui::pos2(gutter.right(), top),
            numbers,
            theme::rgb(theme.text_faint),
        );
}

/// The Pin button's text.
const PIN_LABEL: &str = "Pin selection";

/// The pins of every tab as chips: each jumps to its pin, and its cross
/// removes it. One row, which scrolls sideways when the pins outgrow it.
fn pin_strip(
    ui: &mut Ui,
    theme: &Palette,
    doc: &mut editor::Doc,
    model_ui: &mut super::state::UiState,
) {
    if doc.pins.is_empty() {
        return;
    }
    let mut remove: Option<PinId> = None;
    let mut jump: Option<PinId> = None;
    egui::ScrollArea::horizontal()
        .id_salt("editor-pins")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                // Each cross sits against its own chip, apart from the next.
                super::cache::spacing_x(ui, 0.0);
                for pin in doc.pins.list() {
                    ui.push_id(pin.id, |ui| {
                        if widgets::button(ui, theme, None, &pin.label)
                            .on_hover_text("Go to the pinned code")
                            .clicked()
                        {
                            jump = Some(pin.id);
                        }
                        if widgets::icon_button(ui, theme, Icon::Close, &pin.remove_label).clicked()
                        {
                            remove = Some(pin.id);
                        }
                    });
                    ui.add_space(SPACE_SM);
                }
            });
        });
    if let Some(pin) = jump.and_then(|id| doc.pins.get(id))
        && let Some(index) = doc.tab_index(&pin.file)
    {
        let column = doc
            .tabs
            .get(index)
            .and_then(|tab| tab.text.get(..pin.range.start))
            .map(|before| before.len() - before.rfind('\n').map_or(0, |at| at + 1) + 1);
        model_ui.editor.goto = Some((pin.first_line, column));
        doc.active = index;
    }
    if let Some(id) = remove {
        doc.pins.remove(id);
    }
    ui.add_space(SPACE_XS);
}

/// Keeps `cursor`'s selection in `tab`, or forgets the last one when the
/// cursor selects nothing. Copies the text only when the selection changes.
fn remember(
    selection: &mut Option<Selection>,
    dir: &std::path::Path,
    tab: &editor::Tab,
    cursor: CCursorRange,
) {
    let [from, to] = cursor.sorted_cursors();
    let byte = |chars: usize| {
        tab.text
            .char_indices()
            .nth(chars)
            .map_or(tab.text.len(), |(at, _)| at)
    };
    let range = byte(from.index.0)..byte(to.index.0);
    let Some(text) = tab.text.get(range.clone()).filter(|text| !text.is_empty()) else {
        *selection = None;
        return;
    };
    let same = selection.as_ref().is_some_and(|held| {
        held.range == range && held.file == tab.file && held.dir == dir && held.text == text
    });
    if !same {
        *selection = Some(Selection {
            dir: dir.to_path_buf(),
            file: tab.file.clone(),
            range,
            text: text.to_owned(),
        });
    }
}

/// How strongly a pinned range is tinted, of 255. The theme's warning colour
/// keeps it apart from the selection, which is the accent's.
const PIN_TINT: u8 = 46;

/// The tint of `pin`, a rect a line, and a bar at the left of each.
fn tint(
    shapes: &mut Vec<egui::Shape>,
    theme: &Palette,
    galley: &egui::Galley,
    origin: egui::Pos2,
    pin: &Pin,
) {
    let warning = theme::rgb(theme.warning);
    let wash =
        egui::Color32::from_rgba_unmultiplied(warning.r(), warning.g(), warning.b(), PIN_TINT);
    let mut row_start = 0;
    for row in &galley.rows {
        let glyphs = row.glyphs.len();
        let row_end = row_start + glyphs + usize::from(row.ends_with_newline);
        let from = pin.chars.start.max(row_start);
        let to = pin.chars.end.min(row_end);
        if from < to {
            let left = row.x_offset(CharIndex((from - row_start).min(glyphs)));
            // A pinned newline shows as a little past the line's end.
            let right = if to > row_start + glyphs {
                row.x_offset(CharIndex(glyphs)) + SPACE_SM
            } else {
                row.x_offset(CharIndex(to - row_start))
            };
            let rect = row.rect();
            let line = egui::Rect::from_min_max(
                egui::pos2(rect.left() + left, rect.top()),
                egui::pos2(rect.left() + right, rect.bottom()),
            )
            .translate(origin.to_vec2() - egui::vec2(galley.rect.left(), 0.0));
            shapes.push(egui::Shape::rect_filled(line, 0.0, wash));
            let edge = origin.x - SPACE_XS;
            shapes.push(egui::Shape::rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(edge, line.top()),
                    egui::pos2(edge + 2.0, line.bottom()),
                ),
                0.0,
                warning,
            ));
        }
        row_start = row_end;
        if row_start >= pin.chars.end {
            break;
        }
    }
}

/// The numbers 1 to `lines`, one a line, right-aligned; the last result
/// again when the count, font and colour are the same.
fn numbers(
    cache: &mut Option<(u64, LayoutJob)>,
    lines: usize,
    font: &egui::FontId,
    colour: egui::Color32,
) -> LayoutJob {
    use std::fmt::Write as _;
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (lines, font, colour).hash(&mut hasher);
    let key = hasher.finish();
    if let Some((cached, job)) = cache.as_ref()
        && *cached == key
    {
        return job.clone();
    }
    let mut text = String::new();
    for line in 1..=lines {
        let end = if line == lines { "" } else { "\n" };
        // Writing to a String cannot fail.
        let _ = write!(text, "{line}{end}");
    }
    let mut job = LayoutJob::simple(text, font.clone(), colour, f32::INFINITY);
    job.halign = egui::Align::RIGHT;
    *cache = Some((key, job.clone()));
    job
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

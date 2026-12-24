// ============================================================================
// Module:       strobe_app::ui::playlist
// Description:  The LIST pane: the load field, the playlist's timeline with
//               each cue's computed start, length and state, the cue
//               commands, and the Generate dialog.
//
// Dependencies: egui; super::{model, theme, widgets, icon}, crate::{show,
//               icon, workspace}
// ============================================================================

//! The Playlist pane (UI_DESIGN section 13), its top half in
//! `super::form`'s grammar (UI review step 3, D470).
//!
//! With nothing loaded it is a page: open a playlist file (typed, or with
//! Browse, the system's dialog), or generate one from the library. Loaded:
//!
//! ```text
//! PLAYLIST                                                    x
//! (an error banner, or the compile progress)
//! [ Example: lobby                     [Open...] [Save] [Unload] ]
//! [   12 cues . 42:10 . loops . anchored 09:00                    ]
//! [+30 s] [Restart] [Skip section] [Record moves]   [Generate...]
//! ( what is being recorded, and into which cue, while something is )
//! ( the Generate form, when open )
//! > 1  aurora-gradient            3:00       NOW
//!      0:00  crossfade 0:04 . Morning        09:00:00
//!   2  voronoi-glass              3:00       NEXT
//! ```
//!
//! The card of the selected cue ends with its recorded control moves (D1300):
//! what they do when they run out, and a row per control with its points,
//! whether the operator has taken it over, and Clear.
//!
//! The pane edits nothing itself: loading, jumping, generating and saving
//! are [`Action`]s the app carries out, because they touch files, scenes
//! and the clock. What it shows is read off the [`Show`]:
//! the rows (built once per playlist), the clock (current cue, next cue,
//! failed cues) and the precompile progress.
//!
//! Every cue shows its state in words and an icon, never colour alone:
//! `NOW`, `NEXT`, `skipped` (with the reason on hover), or nothing. A cue
//! whose scene failed to compile stays in the list, struck out in meaning
//! if not in glyphs, so the timeline still matches the file.

use super::form::{self, Row};
use super::icon as icons;
use super::model::{Action, Model};
use super::theme::{self, SPACE_MD, SPACE_SM, SPACE_XS};
use super::widgets::{self, Tone};
use crate::icon::Icon;
use crate::palette::Palette;
use crate::show::generate::TransitionChoice;
use crate::show::view::{self, CueRow};
use crate::show::{Phase, Show};
use crate::workspace::Pane;
use egui::{CornerRadius, Rect, Sense, Ui, Vec2};
use strobe_playlist::inspect::{self, Field, Selection, Shared, Source};
use strobe_playlist::{Bank, CueMoves, Lane, MovesEnd, TimeBase};

/// How the card names a shader transition it cannot edit: `Shader: wipe.glsl`.
fn shader_label(path: &std::path::Path) -> String {
    let name = path
        .file_name()
        .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy());
    format!("Shader: {name}")
}

/// Cue lines the Generate preview lists.
const PREVIEW_LINES: usize = 6;

/// Draws the pane's contents.
pub fn show(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let dirty = model.playlist.show.is_some() && model.playlist.ui.dirty;
    let header = widgets::pane_header(ui, theme, Icon::Playlist, Pane::Playlist.title(), |ui| {
        if dirty {
            unsaved_chip(ui, theme);
        }
    });
    if header {
        model.ui.panes.close(Pane::Playlist);
    }
    let show = model.playlist.show;
    let Some(show) = show else {
        empty(ui, model, theme, actions);
        return;
    };
    status(ui, model, theme);
    summary(ui, model, show, theme, actions);
    if show.phase() == Phase::Compiling {
        compiling(ui, show, theme);
    }
    command_row(ui, model, show, theme, actions);
    external_change(ui, model, theme, actions);
    recovery(ui, model, theme, actions);
    if model.playlist.ui.generate_open {
        generate_card(ui, model, theme, actions);
    }
    cue_card(ui, model, show, theme, actions);
    disabled_cues(ui, show, model.playlist.ui.dirty, theme, actions);
    ui.add_space(SPACE_XS);
    timeline(ui, model, show, theme, actions);
}

/// The cues the playlist keeps but skips, which the timeline does not list,
/// each with Enable (D213). Folded away until opened; absent when there
/// are none.
fn disabled_cues(
    ui: &mut Ui,
    show: &Show,
    dirty: bool,
    theme: &Palette,
    actions: &mut Vec<Action>,
) {
    let sections = &show.playlist().sections;
    let count = sections
        .iter()
        .flat_map(|section| &section.cues)
        .filter(|cue| !cue.enabled)
        .count();
    if count == 0 {
        return;
    }
    // M3's collapsible section (D830): a header row with its chevron, one
    // Tab stop, announced with its expanded state.
    let title = if dirty {
        format!("Disabled cues ({count}) · unsaved")
    } else {
        format!("Disabled cues ({count})")
    };
    egui_material3::MaterialExpansion::new("disabled-cues", title).show(ui, |ui| {
        for (s, section) in sections.iter().enumerate() {
            for (c, cue) in section
                .cues
                .iter()
                .enumerate()
                .filter(|(_, cue)| !cue.enabled)
            {
                ui.horizontal(|ui| {
                    if widgets::text_button(ui, None, "Enable")
                        .on_hover_text("Play this cue again (Save to keep the change)")
                        .clicked()
                    {
                        actions.push(Action::EditCue {
                            at: crate::show::edit::At { section: s, cue: c },
                            edit: crate::show::edit::CueEdit::SetEnabled(true),
                        });
                    }
                    ui.label(
                        egui::RichText::new(format!("{} · {}", section.name, cue.scene.to_text()))
                            .small()
                            .color(theme::rgb(theme.text_faint)),
                    );
                });
            }
        }
    });
}

/// The playlist file row: the path, typed or chosen with Browse, and Open.
/// Enter in the field opens too.
fn open_row(
    group: &mut form::Group<'_>,
    model: &mut Model<'_>,
    theme: &Palette,
    actions: &mut Vec<Action>,
) {
    let picking = model.picking;
    group.wide_row(
        Row::new("Playlist file").description(
            "A .toml playlist. One with an error is refused, and says where the error is.",
        ),
        |ui| {
            let ready = !model.playlist.ui.path.trim().is_empty();
            let go = ui
                .add_enabled_ui(ready, |ui| widgets::primary_button(ui, theme, "Open"))
                .inner
                .clicked();
            if widgets::browse_button(ui, theme, picking) {
                actions.push(Action::Browse(crate::picker::Purpose::Playlist));
            }
            let width = ui.available_size_before_wrap().x;
            let edit = form::field(
                ui,
                theme,
                "Playlist file",
                &mut model.playlist.ui.path,
                "Path to a .toml playlist",
                width,
            );
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let path = model.playlist.ui.path.trim().to_string();
            if (go || enter) && !path.is_empty() {
                super::guard::load_playlist(model, actions, path);
            }
        },
    );
}

/// The last load's outcome.
fn status(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette) {
    let mut dismissed = false;
    if let Some((is_error, message)) = &model.playlist.ui.status {
        let tone = if *is_error { Tone::Error } else { Tone::Info };
        widgets::banner(ui, theme, tone, message, |ui| {
            dismissed = widgets::button(ui, theme, None, "Dismiss").clicked();
        });
        ui.add_space(SPACE_XS);
    }
    if dismissed {
        model.playlist.ui.status = None;
    }
}

/// The file changed on disk while there were unsaved edits (D213): both
/// are kept until the operator picks one.
fn external_change(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let Some(path) = model.playlist.ui.external_change.clone() else {
        return;
    };
    let message = format!(
        "{path} changed on disk. Your unsaved edits are kept: Save writes them over the file, \
         or take the file's version instead."
    );
    widgets::banner(ui, theme, Tone::Warning, &message, |ui| {
        if widgets::button(ui, theme, None, "Use the file")
            .on_hover_text("Throw away the unsaved edits and load the file as it is now")
            .clicked()
        {
            actions.push(Action::ReloadPlaylistFromDisk);
        }
    });
    ui.add_space(SPACE_XS);
}

/// A run ended with unsaved edits, and their autosave is newer than the
/// file (D943).
fn recovery(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let Some(path) = model.playlist.ui.recovery.clone() else {
        return;
    };
    let message = format!(
        "{path} has unsaved edits from the last run, kept by the autosave. Recover them, or \
         discard them and keep the file as it is."
    );
    widgets::banner(ui, theme, Tone::Warning, &message, |ui| {
        if widgets::button(ui, theme, None, "Recover unsaved edits").clicked() {
            actions.push(Action::RecoverPlaylistEdits);
        }
        if widgets::button(ui, theme, None, "Discard").clicked() {
            actions.push(Action::DiscardPlaylistRecovery);
        }
    });
    ui.add_space(SPACE_XS);
}

/// What a button adds to its label's width: the padding either side.
const BUTTON_PADDING: f32 = 24.0;

/// The mark every place an edit can be made shows while the playlist
/// differs from its file (D714): a word and an icon, not colour alone.
pub(super) fn unsaved_chip(ui: &mut Ui, theme: &Palette) {
    widgets::status_chip(ui, Icon::Info, "Unsaved", theme.warning)
        .on_hover_text("Edits are kept in memory until Save writes them to the file");
}

/// Where a field's value comes from across the selection, in words
/// (D213, D714).
fn source_words(source: &Shared<Source>, field: Field, count: usize) -> &'static str {
    use strobe_playlist::Origin;
    let own_field = matches!(field, Field::Preset | Field::Media);
    match source {
        Shared::Same(Source::Overridden) if count > 1 => "set on each cue",
        Shared::Same(Source::Overridden) => "set on this cue",
        Shared::Same(Source::Inherited(Origin::Section)) => "inherited from the section",
        Shared::Same(Source::Inherited(Origin::Playlist)) => "inherited from the playlist",
        // `resolve` never names the cue as an inherited origin; it reads
        // as overridden if it ever does.
        Shared::Same(Source::Inherited(Origin::Cue)) => "set on this cue",
        // Nothing to say: "the scene's own" already is where it comes from.
        Shared::Same(Source::Inherited(Origin::Builtin)) if own_field => "",
        Shared::Same(Source::Inherited(Origin::Builtin)) => "the default",
        Shared::Mixed => "set on some cues, inherited on others",
    }
}

/// The inspector's chip for a field: overridden, inherited or mixed, in a
/// word and an icon as well as a colour.
fn source_chip(
    selection: &Selection,
    field: Field,
    theme: &Palette,
) -> (Icon, &'static str, crate::color::Rgb) {
    if selection.is_mixed(field) {
        return (Icon::More, "Mixed", theme.warning);
    }
    match selection.source(field) {
        Shared::Same(Source::Overridden) => (Icon::Check, "Overridden", theme.accent),
        Shared::Same(Source::Inherited(_)) => (Icon::ArrowDown, "Inherited", theme.text_muted),
        Shared::Mixed => (Icon::More, "Mixed", theme.warning),
    }
}

/// One field's line under its title: what the selection plays and where
/// it comes from, or that the cues differ.
fn field_line(selection: &Selection, field: Field, value: Option<String>) -> String {
    let source = source_words(selection.source(field), field, selection.count);
    match value {
        Some(value) if source.is_empty() => format!("Now {value}."),
        Some(value) => format!("Now {value}, {source}."),
        None => format!("Mixed: the {} cues differ ({source}).", selection.count),
    }
}

/// The selected cue, or cues: each setting with whether it is inherited or
/// overridden, a reset to inherited, and the edits (D213, D230, D714).
/// Every change is an [`Action::EditCue`] or [`Action::EditCues`]; the app
/// rebuilds the playlist and the show keeps its place.
fn cue_card(
    ui: &mut Ui,
    model: &mut Model<'_>,
    show: &Show,
    theme: &Palette,
    actions: &mut Vec<Action>,
) {
    use crate::show::edit::{At, CueEdit};
    let Some(row) = model
        .playlist
        .ui
        .selected
        .and_then(|index| show.rows().get(index))
    else {
        return;
    };
    let at = At {
        section: row.section,
        cue: row.cue,
    };
    let also: Vec<At> = model
        .playlist
        .ui
        .also
        .iter()
        .filter_map(|index| show.rows().get(*index))
        .map(|row| At {
            section: row.section,
            cue: row.cue,
        })
        .collect();
    let positions: Vec<(usize, usize)> = std::iter::once(at)
        .chain(also.iter().copied())
        .map(|at| (at.section, at.cue))
        .collect();
    let Some(selection) = inspect::summarize(show.playlist(), &positions) else {
        return;
    };
    let single = selection.count == 1;
    // The cues differ in a field when its value differs, or when it is set
    // on some and inherited on others: either way a blank box is not a
    // value to write onto all of them.
    let differs = |field: Field| {
        selection.is_mixed(field) || matches!(selection.source(field), Shared::Mixed)
    };
    let mixed = [
        Field::Duration,
        Field::Transition,
        Field::Preset,
        Field::Media,
        Field::Palette,
    ]
    .map(differs);
    let [
        length_mixed,
        transition_mixed,
        preset_mixed,
        media_mixed,
        palette_mixed,
    ] = mixed;
    let blank_mixed = || {
        format!(
            "The {} selected cues differ here: type a value to set on all of them, or use \
             Inherit to remove theirs.",
            selection.count
        )
    };
    let rev = show.rev();
    let dirty = model.playlist.ui.dirty;
    let draft = &mut model.playlist.ui.cue;
    if draft.for_cue != Some((at, rev)) || draft.for_also != model.playlist.ui.also {
        draft.for_cue = Some((at, rev));
        draft.for_also.clone_from(&model.playlist.ui.also);
        let authored = show
            .playlist()
            .sections
            .get(at.section)
            .and_then(|s| s.cues.get(at.cue));
        // A field the cues differ in starts empty, so Set writes only what
        // is typed, never the first cue's value onto the rest.
        draft.length = if length_mixed {
            String::new()
        } else {
            authored
                .and_then(|c| c.settings.duration.as_ref())
                .map(ToString::to_string)
                .unwrap_or_default()
        };
        let transition = authored
            .and_then(|c| c.settings.transition.as_ref())
            .filter(|_| !transition_mixed);
        draft.transition = match transition.map(|t| &t.kind) {
            None => TransitionChoice::Inherit,
            Some(strobe_playlist::TransitionKind::Cut) => TransitionChoice::Cut,
            Some(strobe_playlist::TransitionKind::Crossfade) => TransitionChoice::Crossfade,
            Some(
                strobe_playlist::TransitionKind::FadeThroughBlack
                | strobe_playlist::TransitionKind::Shader(_),
            ) => TransitionChoice::FadeThroughBlack,
        };
        // A shader transition has no choice of its own here: it is kept.
        draft.shader = match transition.map(|t| &t.kind) {
            Some(strobe_playlist::TransitionKind::Shader(path)) => Some(path.clone()),
            _ => None,
        };
        draft.transition_length = transition
            .map(|t| t.duration.to_string())
            .unwrap_or_else(|| "4s".to_string());
        draft.preset = selection
            .preset
            .value
            .same()
            .cloned()
            .flatten()
            .unwrap_or_default();
        draft.media = selection
            .media
            .value
            .same()
            .cloned()
            .flatten()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        // It inherits, so the box holds the cue's own and not the section's.
        draft.palette = if palette_mixed {
            String::new()
        } else {
            authored
                .and_then(|c| c.settings.palette.clone())
                .unwrap_or_default()
        };
    }
    let mut edits: Vec<CueEdit> = Vec::new();
    let mut problem: Option<String> = None;
    let title = match also.len() {
        0 => format!("Cue {}: {}", row.index + 1, row.scene),
        more => format!(
            "Cue {}: {} and {more} more (settings go to all)",
            row.index + 1,
            row.scene
        ),
    };
    let picked = model
        .ui
        .browser
        .selected
        .and_then(|index| model.library.entries.get(index))
        .map(|entry| entry.name.clone());
    let length_line = field_line(
        &selection,
        Field::Duration,
        // Every selected cue plays the same length: the selected row's
        // label says it as the timeline does.
        selection
            .duration
            .value
            .same()
            .map(|_| row.length_label.clone()),
    );
    let transition_line = field_line(
        &selection,
        Field::Transition,
        selection
            .transition
            .value
            .same()
            .map(|_| row.transition_label.clone()),
    );
    let preset_line = field_line(
        &selection,
        Field::Preset,
        selection.preset.value.same().map(|preset| match preset {
            Some(name) => name.clone(),
            None => "the scene's own start".to_string(),
        }),
    );
    let media_line = field_line(
        &selection,
        Field::Media,
        selection.media.value.same().map(|media| match media {
            Some(path) => path.display().to_string(),
            None => "the scene's own".to_string(),
        }),
    );
    let palette_line = field_line(
        &selection,
        Field::Palette,
        selection
            .palette
            .value
            .same()
            .map(|palette| match palette.as_deref() {
                Some(name) if name.eq_ignore_ascii_case(strobe_scene::palette::NONE) => {
                    "no palette".to_string()
                }
                Some(name) => name.to_string(),
                None => "the one in force".to_string(),
            }),
    );
    let chips = Field::ALL.map(|field| source_chip(&selection, field, theme));
    let reset_tip = if single {
        "Remove the value set on this cue, so the section's or the playlist's applies again"
    } else {
        "Remove the value set on each selected cue, so the section's or the playlist's applies again"
    };
    let hint = |field: Field, normal: &'static str| {
        if selection.is_mixed(field) {
            "mixed"
        } else {
            normal
        }
    };
    form::inset(ui, theme, |card| {
        card.block(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(&title)
                        .font(theme::heading_font())
                        .color(theme::rgb(theme.text)),
                );
                if dirty {
                    unsaved_chip(ui, theme);
                }
                let buttons = [
                    (
                        "Delete",
                        CueEdit::Delete,
                        "Remove this cue (Save to keep the change)",
                    ),
                    (
                        "Disable",
                        CueEdit::SetEnabled(false),
                        "Keep it in the file but skip it; it is listed under Disabled cues",
                    ),
                    ("Duplicate", CueEdit::Duplicate, "A copy straight after it"),
                    ("Down", CueEdit::MoveDown, "One place later in its section"),
                    ("Up", CueEdit::MoveUp, "One place earlier in its section"),
                ];
                // The buttons fill from the right whatever room the title
                // left them, so they take the next line where it is too
                // little, rather than draw over the Unsaved chip.
                let font = egui::TextStyle::Button.resolve(ui.style());
                let needed: f32 = buttons
                    .iter()
                    .map(|(label, ..)| {
                        let text = ui.painter().layout_no_wrap(
                            (*label).to_owned(),
                            font.clone(),
                            egui::Color32::PLACEHOLDER,
                        );
                        text.size().x + BUTTON_PADDING + ui.spacing().item_spacing.x
                    })
                    .sum();
                if ui.available_size_before_wrap().x < needed {
                    ui.end_row();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (label, edit, tip) in buttons {
                        if widgets::button(ui, theme, None, label)
                            .on_hover_text(tip)
                            .clicked()
                        {
                            edits.push(edit);
                        }
                    }
                });
            });
        });
        let [
            length_chip,
            transition_chip,
            preset_chip,
            media_chip,
            palette_chip,
        ] = chips;
        let length_row = Row::new("Length").description(&length_line).status(
            length_chip.0,
            length_chip.1,
            length_chip.2,
        );
        card.row(length_row, |ui| {
            if selection.any_overridden(Field::Duration)
                && widgets::button(ui, theme, Some(Icon::Reset), "Inherit")
                    .on_hover_text(reset_tip)
                    .clicked()
            {
                edits.push(CueEdit::SetDuration(None));
            }
            let set = widgets::button(ui, theme, None, "Set").clicked();
            let placeholder = if single {
                row.length_label.as_str()
            } else {
                hint(Field::Duration, "3m, 32 bars")
            };
            let length = form::field(ui, theme, "Length", &mut draft.length, placeholder, 120.0);
            let enter = length.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if set || enter {
                let text = draft.length.trim();
                if text.is_empty() && length_mixed {
                    problem = Some(blank_mixed());
                } else if text.is_empty() {
                    edits.push(CueEdit::SetDuration(None));
                } else {
                    match strobe_playlist::DurationSpec::parse(text) {
                        Ok(spec) => edits.push(CueEdit::SetDuration(Some(spec))),
                        Err(error) => problem = Some(format!("Length: {error}")),
                    }
                }
            }
        });
        let transition_row = Row::new("Transition").description(&transition_line).status(
            transition_chip.0,
            transition_chip.1,
            transition_chip.2,
        );
        card.wide_row(transition_row, |ui| {
            if selection.any_overridden(Field::Transition)
                && widgets::button(ui, theme, Some(Icon::Reset), "Inherit")
                    .on_hover_text(reset_tip)
                    .clicked()
            {
                edits.push(CueEdit::SetTransition(None));
            }
            if widgets::button(ui, theme, None, "Set").clicked() {
                let seconds = || -> Result<strobe_playlist::DurationSpec, String> {
                    strobe_playlist::DurationSpec::parse(&draft.transition_length)
                        .map_err(|e| format!("Transition length: {e}"))
                };
                let kept = draft.shader.clone();
                let spec = match draft.transition {
                    _ if kept.is_some() => seconds().map(|duration| {
                        kept.map(|path| strobe_playlist::TransitionSpec {
                            kind: strobe_playlist::TransitionKind::Shader(path),
                            duration,
                        })
                    }),
                    TransitionChoice::Inherit => Ok(None),
                    TransitionChoice::Cut => Ok(Some(strobe_playlist::TransitionSpec::cut())),
                    TransitionChoice::Crossfade => seconds().map(|duration| {
                        Some(strobe_playlist::TransitionSpec {
                            kind: strobe_playlist::TransitionKind::Crossfade,
                            duration,
                        })
                    }),
                    TransitionChoice::FadeThroughBlack => seconds().map(|duration| {
                        Some(strobe_playlist::TransitionSpec {
                            kind: strobe_playlist::TransitionKind::FadeThroughBlack,
                            duration,
                        })
                    }),
                };
                match spec {
                    Ok(None) if transition_mixed => problem = Some(blank_mixed()),
                    Ok(spec) => edits.push(CueEdit::SetTransition(spec)),
                    Err(why) => problem = Some(why),
                }
            }
            form::field(
                ui,
                theme,
                "Transition length",
                &mut draft.transition_length,
                "4s",
                70.0,
            );
            // A list, not four buttons in a row: the row widened the
            // card past the pane and cut off Set (U-09).
            let options = TransitionChoice::ALL.map(|choice| (Some(choice), choice.label()));
            let held = draft.shader.as_ref().map(|path| shader_label(path));
            let mut chosen = if held.is_some() {
                None
            } else {
                Some(draft.transition)
            };
            let select = widgets::select_with_placeholder(
                ui,
                "cue-transition",
                "Transition",
                &mut chosen,
                &options,
                130.0,
                held.as_deref().unwrap_or(""),
            );
            if select.changed()
                && let Some(choice) = chosen
            {
                draft.transition = choice;
                draft.shader = None;
            }
        });
        let preset_row = Row::new("Preset").description(&preset_line).status(
            preset_chip.0,
            preset_chip.1,
            preset_chip.2,
        );
        card.row(preset_row, |ui| {
            if selection.any_overridden(Field::Preset)
                && widgets::button(ui, theme, Some(Icon::Reset), "Inherit")
                    .on_hover_text("Start from the scene's own values again")
                    .clicked()
            {
                edits.push(CueEdit::SetPreset(None));
            }
            if widgets::button(ui, theme, None, "Set").clicked() {
                if draft.preset.trim().is_empty() && preset_mixed {
                    problem = Some(blank_mixed());
                } else {
                    edits.push(CueEdit::SetPreset(Some(draft.preset.clone())));
                }
            }
            let placeholder = hint(Field::Preset, "the scene's own start");
            form::field(ui, theme, "Preset", &mut draft.preset, placeholder, 160.0);
        });
        let media_row = Row::new("Media")
            .description(&media_line)
            .status(media_chip.0, media_chip.1, media_chip.2)
            .note(
                "A picture or folder of pictures behind syn_Media; a relative path is looked \
                 for beside the playlist.",
                theme.text_faint,
            );
        card.row(media_row, |ui| {
            if selection.any_overridden(Field::Media)
                && widgets::button(ui, theme, Some(Icon::Reset), "Inherit")
                    .on_hover_text("Show the scene's own media again")
                    .clicked()
            {
                edits.push(CueEdit::SetMedia(None));
            }
            if widgets::button(ui, theme, None, "Set").clicked() {
                if draft.media.trim().is_empty() && media_mixed {
                    problem = Some(blank_mixed());
                } else {
                    edits.push(CueEdit::SetMedia(Some(draft.media.clone())));
                }
            }
            let placeholder = hint(Field::Media, "the scene's own");
            form::field(ui, theme, "Media", &mut draft.media, placeholder, 160.0);
        });
        let palette_row = Row::new("Palette")
            .description(&palette_line)
            .status(palette_chip.0, palette_chip.1, palette_chip.2)
            .note(
                "One of the output controls' palettes, by name; \"none\" turns it off.",
                theme.text_faint,
            );
        card.row(palette_row, |ui| {
            if selection.any_overridden(Field::Palette)
                && widgets::button(ui, theme, Some(Icon::Reset), "Inherit")
                    .on_hover_text("Use the section's or the playlist's palette again")
                    .clicked()
            {
                edits.push(CueEdit::SetPalette(None));
            }
            if widgets::button(ui, theme, None, "Set").clicked() {
                let typed = draft.palette.trim();
                if typed.is_empty() && palette_mixed {
                    problem = Some(blank_mixed());
                } else if typed.is_empty()
                    || typed.eq_ignore_ascii_case(strobe_scene::palette::NONE)
                    || model.palettes.library().find(typed).is_some()
                {
                    edits.push(CueEdit::SetPalette(Some(draft.palette.clone())));
                } else {
                    problem = Some(format!("There is no palette called \"{typed}\"."));
                }
            }
            let placeholder = hint(Field::Palette, "the one in force");
            form::field(ui, theme, "Palette", &mut draft.palette, placeholder, 160.0);
        });
        // The cue's note, as the playlist file wrote it (P-15). It belongs
        // to this cue only, so a multi-selection shows none.
        if single && let Some(note) = show.cue_note(row.index) {
            card.row(Row::new("Note").description(note), |_ui| {});
        }
        if single {
            moves_rows(card, show, row, theme, &mut edits);
        }
        let after = match &picked {
            Some(name) => format!("Adds {name}, the scene selected in the library."),
            None => "Select a scene in the library to add it after this cue.".to_string(),
        };
        card.row(Row::new("Add a scene after").description(&after), |ui| {
            let add = ui
                .add_enabled_ui(picked.is_some(), |ui| {
                    widgets::button(ui, theme, Some(Icon::Library), "Add after")
                })
                .inner;
            if add.clicked()
                && let Some(name) = &picked
            {
                edits.push(CueEdit::InsertAfter(strobe_playlist::SceneRef::Library(
                    name.clone(),
                )));
            }
        });
        card.wide_row(
            Row::new("Import a shader after").description(
                "Imported into the library and added as a cue after this one; one already in \
                 the library is used as it is.",
            ),
            |ui| {
                let text = draft.shadertoy.trim().to_string();
                let import = ui
                    .add_enabled_ui(!text.is_empty(), |ui| {
                        widgets::button(ui, theme, Some(Icon::Import), "Import after")
                    })
                    .inner;
                if import.clicked() {
                    actions.push(Action::ImportCueAfter { at, text });
                    draft.shadertoy.clear();
                }
                let width = ui.available_size_before_wrap().x;
                form::field(
                    ui,
                    theme,
                    "Shader to import",
                    &mut draft.shadertoy,
                    "Shadertoy URL or id",
                    width,
                );
            },
        );
        if let Some(why) = &problem {
            card.block(|ui| {
                ui.label(
                    egui::RichText::new(why)
                        .font(theme::description_font())
                        .color(theme::rgb(theme.danger)),
                );
            });
        }
    });
    for edit in edits {
        let shared = matches!(
            edit,
            CueEdit::SetDuration(_)
                | CueEdit::SetTransition(_)
                | CueEdit::SetPreset(_)
                | CueEdit::SetMedia(_)
                | CueEdit::SetPalette(_)
                | CueEdit::SetEnabled(_)
        );
        if shared && !also.is_empty() {
            let mut ats = vec![at];
            ats.extend(also.iter().copied());
            actions.push(Action::EditCues { ats, edit });
        } else {
            actions.push(Action::EditCue { at, edit });
        }
    }
    ui.add_space(SPACE_XS);
}

/// Nothing loaded: a page with the ways to get a playlist: opening a file,
/// picking scenes in the library, or generating one.
fn empty(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    egui::ScrollArea::vertical()
        .id_salt("playlist-empty")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            form::page(
                ui,
                theme,
                "",
                Some(
                    "A show plan: scenes in sections, each cue with its length and transition. \
                     With none loaded, Previous and Next step through the library.",
                ),
                |ui| {
                    status(ui, model, theme);
                    form::group(ui, theme, "Open a playlist", |group| {
                        open_row(group, model, theme, actions);
                    });
                    recent(ui, model, theme, actions);
                    form::group(ui, theme, "Build one from the library", |group| {
                        let row = Row::new("Pick the scenes yourself").description(
                            "Ctrl-click them in order, then New playlist from these. Or start \
                             with one from its ... menu, and add the rest the same way.",
                        );
                        group.row(row, |ui| {
                            if widgets::button(ui, theme, Some(Icon::Library), "Open library")
                                .clicked()
                            {
                                model.ui.panes.open(Pane::Browser);
                            }
                        });

                        let open = model.playlist.ui.generate_open;
                        group.row(
                            Row::new("Let Strobe pick")
                                .description("By tags, for a length, with a transition."),
                            |ui| {
                                if widgets::tool_button(
                                    ui,
                                    theme,
                                    Icon::Playlist,
                                    "Generate...",
                                    open,
                                    "Build a section from the library",
                                )
                                .clicked()
                                {
                                    model.playlist.ui.generate_open = !open;
                                }
                            },
                        );
                        if model.playlist.ui.generate_open {
                            group.block(|ui| generate_form(ui, model, theme, actions));
                        }
                    });
                    ui.add_space(theme::SPACE_LG);
                },
            );
        });
}

/// The playlists opened last (D481), one row each: the file's name, its
/// folder, and Open. Nothing when there are none.
fn recent(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    if model.ui.recent_playlists.is_empty() {
        return;
    }
    let mut open = None;
    form::group(ui, theme, "Recent", |group| {
        for path in &model.ui.recent_playlists {
            let file = std::path::Path::new(path);
            let name = file
                .file_stem()
                .map_or_else(|| path.clone(), |stem| stem.to_string_lossy().into_owned());
            let folder = file
                .parent()
                .map(|dir| dir.display().to_string())
                .filter(|dir| !dir.is_empty())
                .unwrap_or_else(|| "the working folder".to_string());
            group.row(Row::new(&name).description(&folder), |ui| {
                if widgets::button(ui, theme, None, "Open")
                    .on_hover_text(path.as_str())
                    .clicked()
                {
                    open = Some(path.clone());
                }
            });
        }
    });
    // Through the guard, as the Open button's own path is (U-17).
    if let Some(path) = open {
        super::guard::load_playlist(model, actions, path);
    }
}

/// Name, size, loop and anchor, the file, and the file commands.
fn summary(
    ui: &mut Ui,
    model: &mut Model<'_>,
    show: &Show,
    theme: &Palette,
    actions: &mut Vec<Action>,
) {
    let timeline = show.clock().timeline();
    let loop_word = match timeline.loop_mode() {
        strobe_playlist::LoopMode::Stop => "plays once",
        strobe_playlist::LoopMode::Loop => "loops",
        strobe_playlist::LoopMode::LoopSection => "loops the section",
    };
    let anchor = timeline.wall_time(0).map_or_else(String::new, |t| {
        // 09:00:00 reads 09:00; only the seconds go, and only when zero.
        let text = t.to_string();
        format!(
            "  ·  anchored {}",
            text.strip_suffix(":00").unwrap_or(&text)
        )
    });
    let runtime = view::clock(timeline.total_runtime());
    let open = if timeline.has_open_ended() {
        " (some cues wait for you)"
    } else {
        ""
    };
    let meta = format!(
        "{} cues  ·  {runtime}{open}  ·  {loop_word}{anchor}",
        show.rows().len()
    );
    let file = show
        .source()
        .map_or_else(|| "Not saved yet".to_string(), |p| p.display().to_string());
    let picking = model.picking;
    let dirty = model.playlist.ui.dirty;
    form::inset(ui, theme, |card| {
        let mut row = Row::new(show.name())
            .description(&meta)
            .note(&file, theme.text_faint);
        if dirty {
            row = row.status(Icon::Info, "Unsaved", theme.warning);
        }
        card.wide_row(row, |ui| {
            if widgets::button(ui, theme, Some(Icon::Close), "Unload")
                .on_hover_text("Stop the playlist and go back to library order")
                .clicked()
            {
                super::guard::unload_playlist(model, actions);
            }
            // One with no file yet is asked where it goes: this page has no
            // path field while a playlist is loaded (D1154). It waits while
            // a dialog is up, as Open does.
            let asks = show.source().is_none();
            let save = ui
                .add_enabled_ui(!(asks && picking), |ui| {
                    widgets::button(ui, theme, Some(Icon::Copy), "Save").on_hover_text(
                        "Write the playlist to its file. Comments in it are kept where the \
                         content around them still matches.",
                    )
                })
                .inner;
            if save.clicked() {
                actions.push(if asks {
                    Action::Browse(crate::picker::Purpose::SavePlaylist)
                } else {
                    Action::SavePlaylist
                });
            }
            let open = ui
                .add_enabled_ui(!picking, |ui| {
                    widgets::button(ui, theme, Some(Icon::Folder), "Open...")
                        .on_hover_text("Open another playlist file")
                })
                .inner;
            if open.clicked() {
                actions.push(Action::Browse(crate::picker::Purpose::Playlist));
            }
        });
    });
    ui.add_space(SPACE_SM);
}

/// What a skipped cue's row says about it, by why its scene cannot play: a
/// scene the context was lost around compiled, and one an earlier run froze
/// on is not a compile error either.
fn skip_detail(reason: &str) -> &'static str {
    match crate::show::run::SkipKind::of(reason) {
        crate::show::run::SkipKind::Compile => "skipped: its scene failed to compile",
        crate::show::run::SkipKind::LostContext => {
            "skipped for this run: set aside after a lost graphics context"
        }
        crate::show::run::SkipKind::LostWhilePlaying => {
            "skipped for this run: set aside after a lost graphics context while it played"
        }
        crate::show::run::SkipKind::Hung => "skipped: it hung the GPU in an earlier run",
    }
}

/// The precompile's progress bar, in words and a meter.
fn compiling(ui: &mut Ui, show: &Show, theme: &Palette) {
    let progress = show.progress();
    let fraction = if progress.total == 0 {
        1.0
    } else {
        progress.done as f32 / progress.total as f32
    };
    ui.horizontal(|ui| {
        icons::show(ui, Icon::Refresh, icons::INLINE, theme::rgb(theme.accent));
        ui.label(
            egui::RichText::new(format!(
                "Compiling {} of {}{}",
                progress.done,
                progress.total,
                {
                    let tally = show.tally();
                    let mut note = Vec::new();
                    if tally.failed > 0 {
                        note.push(format!("{} failed", tally.failed));
                    }
                    if tally.lost_context + tally.hung > 0 {
                        note.push(format!("{} set aside", tally.lost_context + tally.hung));
                    }
                    if note.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", note.join(", "))
                    }
                }
            ))
            .small(),
        );
    });
    let width = ui.available_width();
    widgets::meter(ui, theme, fraction, theme.accent, width);
    ui.add_space(SPACE_XS);
}

/// The cue commands and the file buttons.
fn command_row(
    ui: &mut Ui,
    model: &mut Model<'_>,
    show: &Show,
    theme: &Palette,
    actions: &mut Vec<Action>,
) {
    let playing = show.phase() == Phase::Ready && show.clock().current().is_some();
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(playing, |ui| {
            if widgets::button(ui, theme, None, "+30 s")
                .on_hover_text("Give the current cue 30 more seconds (E)")
                .clicked()
            {
                actions.push(Action::ExtendCue);
            }
            if widgets::button(ui, theme, Some(Icon::Reset), "Restart")
                .on_hover_text("Start the current cue again (R)")
                .clicked()
            {
                actions.push(Action::RestartCue);
            }
            if widgets::button(ui, theme, Some(Icon::Next), "Skip section")
                .on_hover_text("Go to the first cue of the next section (Shift+Right)")
                .clicked()
            {
                actions.push(Action::SkipSection);
            }
        });
        let recording = show.moves().is_recording();
        ui.add_enabled_ui(playing || recording, |ui| {
            let (label, tip) = if recording {
                (
                    "Stop recording",
                    "Stop, and keep the moves in the cue. The end of the cue stops it too.",
                )
            } else {
                (
                    "Record moves",
                    "Record the controls you move from here to the cue's end, however you move \
                     them. The cue replays them each time it plays.",
                )
            };
            if widgets::tool_button(ui, theme, Icon::Controls, label, recording, tip).clicked() {
                actions.push(Action::RecordMoves);
            }
        });
        let open = model.playlist.ui.generate_open;
        if widgets::tool_button(
            ui,
            theme,
            Icon::Playlist,
            "Generate...",
            open,
            "Add a generated section",
        )
        .clicked()
        {
            model.playlist.ui.generate_open = !open;
        }
    });
    if let Some((section, cue, controls)) = show.moves().recording() {
        let place = show
            .rows()
            .iter()
            .find(|row| row.section == section && row.cue == cue)
            .map_or(cue, |row| row.index)
            + 1;
        let got = match controls {
            0 => "move a control".to_string(),
            1 => "1 control so far".to_string(),
            more => format!("{more} controls so far"),
        };
        ui.horizontal(|ui| {
            icons::show(ui, Icon::Controls, icons::INLINE, theme::rgb(theme.danger));
            ui.label(
                egui::RichText::new(format!("Recording into cue {place}: {got}"))
                    .small()
                    .color(theme::rgb(theme.danger)),
            );
        });
    }
    ui.add_space(SPACE_XS);
}

/// `16 bars`, `6 beats`, or `1:04`: how long a recording is.
fn moves_length(moves: &CueMoves) -> String {
    const BAR: f64 = 4.0;
    match moves.base {
        TimeBase::Seconds => view::clock(moves.length),
        TimeBase::Beats if moves.length % BAR == 0.0 => match moves.length / BAR {
            1.0 => "1 bar".to_string(),
            bars => format!("{bars} bars"),
        },
        TimeBase::Beats => format!("{} beats", moves.length),
    }
}

/// `12 points, beats 0 to 28`, `2 presses, 0:04 to 1:10`.
fn lane_line(lane: &Lane, base: TimeBase) -> String {
    let count = lane.points.len();
    let what = match (lane.values, count) {
        (0, 1) => "press",
        (0, _) => "presses",
        (_, 1) => "point",
        (_, _) => "points",
    };
    let from = lane.points.first().map_or(0.0, |point| point.at);
    let to = lane.points.last().map_or(0.0, |point| point.at);
    match (base, count) {
        (TimeBase::Beats, 0 | 1) => format!("{count} {what}, beat {from}"),
        (TimeBase::Beats, _) => format!("{count} {what}, beats {from} to {to}"),
        (TimeBase::Seconds, 0 | 1) => format!("{count} {what}, {}", view::clock(from)),
        (TimeBase::Seconds, _) => format!(
            "{count} {what}, {} to {}",
            view::clock(from),
            view::clock(to)
        ),
    }
}

/// The cue's recorded control moves on its card: what they do at their end,
/// and a row for each control.
fn moves_rows(
    card: &mut form::Group<'_>,
    show: &Show,
    row: &CueRow,
    theme: &Palette,
    edits: &mut Vec<crate::show::edit::CueEdit>,
) {
    use crate::show::edit::CueEdit;
    let moves = show
        .clock()
        .timeline()
        .cues()
        .get(row.index)
        .and_then(|cue| cue.resolved.moves.as_ref());
    let Some(moves) = moves else {
        card.row(
            Row::new("Recorded moves").description(
                "None. Press Record moves while this cue plays, then move its controls.",
            ),
            |_ui| {},
        );
        return;
    };
    let count = moves.lanes();
    let line = format!(
        "{count} control{} over {}. At the end they {}.",
        if count == 1 { "" } else { "s" },
        moves_length(moves),
        match moves.end {
            MovesEnd::Hold => "stay where they are",
            MovesEnd::Loop => "start over",
        }
    );
    card.row(Row::new("Recorded moves").description(&line), |ui| {
        if widgets::button(ui, theme, Some(Icon::Reset), "Clear all")
            .on_hover_text("Forget every move recorded into this cue")
            .clicked()
        {
            edits.push(CueEdit::ClearMoves);
        }
        let segments = [
            (Icon::Pause, "Hold", "Controls stay at their last point"),
            (Icon::Refresh, "Loop", "The recording starts over"),
        ];
        let active = usize::from(moves.end == MovesEnd::Loop);
        if let Some(chosen) =
            widgets::segmented(ui, theme, "cue-moves-end", &segments, active, 100.0)
            && chosen != active
        {
            edits.push(CueEdit::SetMovesEnd(if chosen == 0 {
                MovesEnd::Hold
            } else {
                MovesEnd::Loop
            }));
        }
    });
    let live = show.phase() == Phase::Ready && show.clock().current() == Some(row.index);
    for bank in [Bank::Scene, Bank::Output] {
        for (name, lane) in moves.bank(bank) {
            let title = match bank {
                Bank::Scene => name.clone(),
                Bank::Output => format!("{name} (output)"),
            };
            let line = lane_line(lane, moves.base);
            let mut lane_row = Row::new(&title).description(&line);
            if live && show.moves().is_taken(bank, name) {
                lane_row =
                    lane_row.status(Icon::Controls, "Yours until the cue ends", theme.warning);
            } else if live {
                lane_row = lane_row.status(Icon::Play, "Replaying", theme.accent);
            }
            card.row(lane_row, |ui| {
                if widgets::button(ui, theme, None, "Clear")
                    .on_hover_text("Forget this control's moves")
                    .clicked()
                {
                    edits.push(CueEdit::ClearLane(bank, name.clone()));
                }
            });
        }
    }
}

/// The Generate form, in the loaded pane above the cue list.
fn generate_card(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    generate_form(ui, model, theme, actions);
    ui.add_space(SPACE_SM);
}

/// The Generate form: an inset card of setting rows, the buttons, and what
/// the last Preview made.
fn generate_form(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let mut changed = false;
    let state = &mut *model.playlist.ui;
    form::inset(ui, theme, |rows| {
        let form = &mut state.form;
        let fields: [(&str, &mut String, &str, &str); 7] = [
            (
                "Section",
                &mut form.section_name,
                "The new section's name.",
                "Late set",
            ),
            (
                "Target length",
                &mut form.target,
                "How long the section runs: 30m, 1h30m, 4h.",
                "1h",
            ),
            (
                "Pool",
                &mut form.pool,
                "Tags or words to pick scenes by, comma separated: a scene's tags, a word in \
                 its name, or its whole name. Empty is the whole library.",
                "ambient, slow",
            ),
            (
                "Exclude",
                &mut form.exclude,
                "Tags or words never to pick, even if the pool asks for them.",
                "heavy, dark",
            ),
            (
                "Cue duration",
                &mut form.duration,
                "Each cue's length: 3m, 90s, 32 bars, rand(2m, 4m).",
                "3m",
            ),
            (
                "No-repeat",
                &mut form.window,
                "How many recent scenes not to play again.",
                "8",
            ),
            (
                "Seed",
                &mut form.seed,
                "The same seed gives the same section.",
                "1",
            ),
        ];
        for (title, text, description, hint) in fields {
            rows.row(Row::new(title).description(description), |ui| {
                let width = ui.available_size_before_wrap().x;
                changed |= form::field(ui, theme, title, text, hint, width).changed();
            });
        }
        rows.wide_row(
            Row::new("Transition").description("How generated cues arrive."),
            |ui| {
                let options = TransitionChoice::ALL.map(|choice| (choice, choice.label()));
                changed |= widgets::select(
                    ui,
                    "generate-transition",
                    "Transition",
                    &mut form.transition,
                    &options,
                    130.0,
                )
                .changed();
            },
        );
        if matches!(
            form.transition,
            TransitionChoice::Crossfade | TransitionChoice::FadeThroughBlack
        ) {
            rows.row(
                Row::new("Transition length").description("How long each transition takes."),
                |ui| {
                    changed |= form::field(
                        ui,
                        theme,
                        "Transition length",
                        &mut form.transition_length,
                        "0:04",
                        80.0,
                    )
                    .changed();
                },
            );
        }
        let can_add = matches!(state.preview, Some(Ok(_)));
        rows.block(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::button(ui, theme, Some(Icon::Close), "Close").clicked() {
                    state.generate_open = false;
                }
                ui.add_enabled_ui(can_add, |ui| {
                    if widgets::button(ui, theme, Some(Icon::Check), "Add to playlist").clicked() {
                        actions.push(Action::GenerateCommit);
                    }
                });
                if widgets::primary_button(ui, theme, "Preview").clicked() {
                    actions.push(Action::GeneratePreview);
                }
            });
        });
    });
    if changed {
        // The preview was made from other fields.
        state.preview = None;
        state.excluded.clear();
    }
    preview_result(ui, model, theme);
}

/// What the last Preview made.
fn preview_result(ui: &mut Ui, model: &Model<'_>, theme: &Palette) {
    match &model.playlist.ui.preview {
        None => {}
        Some(Err(message)) => {
            ui.add_space(SPACE_XS);
            ui.label(
                egui::RichText::new(message)
                    .small()
                    .color(theme::rgb(theme.danger)),
            );
        }
        Some(Ok(made)) => {
            ui.add_space(SPACE_XS);
            ui.label(
                egui::RichText::new(format!(
                    "{} cues, about {}, from a pool of {} scene(s), no repeat within {}",
                    made.section.cues.len(),
                    view::clock(made.estimated_seconds),
                    made.pool_size,
                    made.effective_window
                ))
                .small()
                .color(theme::rgb(theme.success)),
            );
            let every: Vec<String> = made
                .pool
                .iter()
                .map(|(name, why)| format!("{name}: {why}"))
                .collect();
            ui.label(
                egui::RichText::new(format!(
                    "Pool: {}",
                    crate::show::generate::pool_summary(&made.pool)
                ))
                .small()
                .color(theme::rgb(theme.text_muted)),
            )
            .on_hover_text(every.join("\n"));
            let excluded = &model.playlist.ui.excluded;
            if !excluded.is_empty() {
                // Why the rest were skipped, so an exclusion is never a
                // mystery (D264).
                let each: Vec<String> = excluded
                    .iter()
                    .map(|(name, why)| format!("{name}: {why}"))
                    .collect();
                ui.label(
                    egui::RichText::new(format!(
                        "Skipped: {}",
                        crate::show::generate::pool_summary(excluded)
                    ))
                    .small()
                    .color(theme::rgb(theme.text_muted)),
                )
                .on_hover_text(each.join("\n"));
            }
            for cue in made.section.cues.iter().take(PREVIEW_LINES) {
                let length = cue
                    .settings
                    .duration
                    .as_ref()
                    .map_or_else(String::new, ToString::to_string);
                ui.label(
                    egui::RichText::new(format!("   {}   {length}", cue.scene))
                        .small()
                        .color(theme::rgb(theme.text_muted)),
                );
            }
            if made.section.cues.len() > PREVIEW_LINES {
                ui.label(
                    egui::RichText::new(format!(
                        "   and {} more",
                        made.section.cues.len() - PREVIEW_LINES
                    ))
                    .small()
                    .color(theme::rgb(theme.text_faint)),
                );
            }
        }
    }
}

/// The cue list, virtualised: a 4-hour, 80-cue show draws a screenful.
/// The cue list, virtualised, scrolled to the current cue once per cue.
/// The side panel's Playlist tab draws the same list (D283).
pub(super) fn timeline(
    ui: &mut Ui,
    model: &mut Model<'_>,
    show: &Show,
    theme: &Palette,
    actions: &mut Vec<Action>,
) {
    let rows = show.rows();
    if rows.is_empty() {
        widgets::empty_state(
            ui,
            theme,
            Icon::Playlist,
            "No cues",
            "Every cue in this playlist is disabled, or there are none. Add scenes from the library, or use Generate.",
        );
        return;
    }
    let current = show.clock().current();
    let next = show.clock().peek_next();
    super::cache::spacing_y(ui, 0.0);
    let mut area = egui::ScrollArea::vertical()
        .id_salt("playlist-timeline")
        .auto_shrink([false, false]);
    if model.playlist.ui.scrolled_to != current
        && let Some(index) = current
    {
        model.playlist.ui.scrolled_to = current;
        let offset = (index as f32 * cue_row_height() - ui.available_height() / 2.0).max(0.0);
        area = area.vertical_scroll_offset(offset);
    }
    let output = area.show_rows(ui, cue_row_height(), rows.len(), |ui, range| {
        for position in range {
            if let Some(row) = rows.get(position) {
                cue_row(ui, model, show, theme, row, current, next, actions);
            }
        }
    });
    if ui.rect_contains_pointer(output.inner_rect) {
        paste_onto_list(ui, model, show, actions);
        select_all_on_list(ui, model, rows.len());
    }
}

/// Ctrl+A over the cue list with no text field taking the keys selects
/// every cue, so one edit reaches an 80-cue show (U-07). Text fields keep
/// their own select-all.
fn select_all_on_list(ui: &Ui, model: &mut Model<'_>, total: usize) {
    if paste_belongs_to_a_field(ui.ctx()) {
        return;
    }
    let pressed = ui.input(|input| input.modifiers.command && input.key_pressed(egui::Key::A));
    if pressed {
        model.playlist.ui.select_all(total);
    }
}

/// Ctrl+V over the cue list with no text field taking the keys: a
/// Shadertoy URL or id is imported and added after the selected cue (or
/// the current one, or the last), through the card's "Import after"
/// (D229, D714). Anything else says why in the pane's status line.
fn paste_onto_list(ui: &Ui, model: &mut Model<'_>, show: &Show, actions: &mut Vec<Action>) {
    use crate::show::paste::{self, Pasted};
    if paste_belongs_to_a_field(ui.ctx()) {
        return;
    }
    let pasted: Vec<String> = ui.input(|input| {
        input
            .events
            .iter()
            .filter_map(|event| {
                if let egui::Event::Paste(text) = event {
                    Some(text.clone())
                } else {
                    None
                }
            })
            // One paste a frame: a key held down repeats it.
            .take(1)
            .collect()
    });
    let rows = show.rows();
    let anchor = model
        .playlist
        .ui
        .selected
        .or_else(|| show.clock().current())
        .and_then(|index| rows.get(index))
        .or_else(|| rows.last());
    for text in pasted {
        match (paste::read(&text), anchor) {
            (Pasted::Shader(id), Some(row)) => {
                let at = crate::show::edit::At {
                    section: row.section,
                    cue: row.cue,
                };
                model.playlist.ui.status = Some((
                    false,
                    format!(
                        "Importing {id}; it will be added after cue {}.",
                        row.index + 1
                    ),
                ));
                actions.push(Action::ImportCueAfter {
                    at,
                    text: id.as_str().to_string(),
                });
            }
            (Pasted::Shader(_), None) => {
                model.playlist.ui.status =
                    Some((true, "There is no cue to add the shader after.".to_string()));
            }
            (Pasted::Not(why), _) => {
                model.playlist.ui.status = Some((
                    true,
                    format!("Paste a Shadertoy URL or id onto the cue list to add it: {why}."),
                ));
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "paints one row from the pieces the list already holds"
)]
fn cue_row(
    ui: &mut Ui,
    model: &mut Model<'_>,
    show: &Show,
    theme: &Palette,
    row: &CueRow,
    current: Option<usize>,
    next: Option<usize>,
    actions: &mut Vec<Action>,
) {
    let is_now = current == Some(row.index);
    let is_next = next == Some(row.index) && !is_now;
    let failure = show.cue_failure(row.index);
    let selected = model.playlist.ui.selected == Some(row.index)
        || model.playlist.ui.also.contains(&row.index);
    let width = ui.available_width();
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, cue_row_height()), Sense::click());
    let id = egui::Id::unique(("cue-row", row.index));
    let fill = widgets::selection_fill(ui, theme, id, selected, response.hovered(), theme.panel);
    ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
    // A scene dragged from the browser lands straight after this cue (D224).
    if response
        .dnd_hover_payload::<super::browser::LibraryDrag>()
        .is_some()
    {
        let line = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.bottom() - 2.0),
            rect.right_bottom(),
        );
        ui.painter()
            .rect_filled(line, CornerRadius::ZERO, theme::rgb(theme.accent));
    }
    if let Some(dropped) = response.dnd_release_payload::<super::browser::LibraryDrag>() {
        actions.push(Action::EditCue {
            at: crate::show::edit::At {
                section: row.section,
                cue: row.cue,
            },
            edit: crate::show::edit::CueEdit::InsertAfter(strobe_playlist::SceneRef::Library(
                dropped.0.clone(),
            )),
        });
    }
    if is_now {
        widgets::accent_bar(
            ui,
            ui.painter(),
            id,
            rect,
            widgets::Bar::Flush,
            theme.accent,
        );
    }

    let inset = theme::density().row_inset();
    let swatch = egui::pos2(rect.left() + SPACE_MD + 3.0, rect.top() + inset + 8.0);
    ui.painter().circle_filled(
        swatch,
        5.0,
        theme::rgb(widgets::scene_colour(theme, &row.scene)),
    );
    let text_x = rect.left() + SPACE_MD + 18.0;
    let state_width = 72.0;
    // Two lines: the scene, then what the cue does; the length and the
    // clock are right-aligned columns, so the eye runs down them (U-29).
    let right = rect.right() - SPACE_SM;
    let length_right = right - state_width - SPACE_SM;
    let text_width = (length_right - LENGTH_COLUMN - text_x - SPACE_SM).max(40.0);
    let name_colour = if failure.is_some() {
        theme.text_faint
    } else if is_now {
        theme.accent
    } else {
        theme.text
    };
    let name = widgets::truncated(
        ui,
        &format!("{:>2}  {}", row.index + 1, row.scene),
        egui::TextStyle::Body.resolve(ui.style()),
        name_colour,
        text_width,
    );
    ui.painter().galley(
        egui::pos2(text_x, rect.top() + inset),
        name,
        theme::rgb(name_colour),
    );
    widgets::accessible(
        ui,
        &response,
        egui::Role::ListBoxOption,
        &format!("Cue {}: {}", row.index + 1, row.scene),
        Some(selected),
        CornerRadius::ZERO,
    );
    let meta_font = egui::FontId::new(META_SIZE, egui::FontFamily::Proportional);
    let meta_colour = if failure.is_some() {
        theme.danger
    } else {
        theme.text_muted
    };
    let meta_y = rect.bottom() - inset - META_SIZE - 3.0;
    // Right column of line two: when it starts.
    let clock_text = match (failure, &row.wall) {
        (Some(_), _) => String::new(),
        (None, Some(wall)) => format!("at {} \u{b7} {wall}", view::clock(row.start)),
        (None, None) => format!("at {}", view::clock(row.start)),
    };
    let clock_galley =
        ui.painter()
            .layout_no_wrap(clock_text, meta_font.clone(), theme::rgb(meta_colour));
    let clock_width = clock_galley.size().x;
    ui.painter().galley(
        egui::pos2(right - clock_width, meta_y),
        clock_galley,
        theme::rgb(meta_colour),
    );
    if failure.is_none() {
        // Right column of line one: how long it runs.
        ui.painter().text(
            egui::pos2(length_right, rect.top() + inset),
            egui::Align2::RIGHT_TOP,
            &row.length_label,
            egui::TextStyle::Body.resolve(ui.style()),
            theme::rgb(theme.text),
        );
    }
    let detail = match failure {
        Some(reason) => format!("{}   {}", skip_detail(reason), row.section_name),
        None => format!("{} \u{b7} {}", row.transition_label, row.section_name),
    };
    let galley = widgets::truncated(
        ui,
        &detail,
        meta_font,
        meta_colour,
        (right - clock_width - SPACE_MD - text_x).max(40.0),
    );
    ui.painter()
        .galley(egui::pos2(text_x, meta_y), galley, theme::rgb(meta_colour));

    // The state, at the right edge: words and an icon.
    let state: Option<(Icon, &str, _)> = if failure.is_some() {
        Some((Icon::Error, "skipped", theme.danger))
    } else if is_now {
        Some((Icon::Play, "NOW", theme.accent))
    } else if is_next {
        Some((Icon::Next, "NEXT", theme.text_muted))
    } else if row.open_ended {
        Some((Icon::Pause, "manual", theme.text_faint))
    } else {
        None
    };
    if let Some((icon, word, colour)) = state {
        icons::paint(
            ui.painter(),
            Rect::from_center_size(
                egui::pos2(right - state_width + 8.0, rect.top() + inset + 8.0),
                Vec2::splat(icons::DISCLOSURE),
            ),
            icon,
            theme::rgb(colour),
        );
        ui.painter().text(
            egui::pos2(right - state_width + 20.0, rect.top() + inset + 8.0),
            egui::Align2::LEFT_CENTER,
            word,
            egui::FontId::new(META_SIZE, egui::FontFamily::Proportional),
            theme::rgb(colour),
        );
    }

    let hover = match failure {
        Some(reason) => format!("{}: {reason}", row.scene),
        None => {
            format!(
                "Double-click or press Enter to jump here. {} control override(s).",
                row.overrides
            ) + &match row.moves {
                0 => String::new(),
                1 => " Replays 1 control's recorded moves.".to_string(),
                more => format!(" Replays {more} controls' recorded moves."),
            }
        }
    };
    let response = response.on_hover_text(hover);
    // Right-click: jump here, or queue it to follow the cue now playing
    // without cutting (U-23, D929).
    if failure.is_none() {
        widgets::context_menu(&response, |ui| {
            if widgets::menu_item(ui, None, "Jump to this cue", true).clicked() {
                actions.push(Action::JumpToCue(row.index));
                ui.close();
            }
            if widgets::menu_item(ui, None, "Play next (no cut)", !is_now).clicked() {
                actions.push(Action::PlayNextCue(row.index));
                ui.close();
            }
        });
    }
    if response.clicked() {
        let list = &mut model.playlist.ui;
        let modifiers = ui.input(|input| input.modifiers);
        // Shift-click selects the run from the selected cue (U-07);
        // Ctrl-click adds a cue to the selection or takes it out (D230).
        if modifiers.shift && !modifiers.command {
            list.select_range(row.index);
        } else if modifiers.command && list.selected.is_some() {
            if list.selected == Some(row.index) {
                list.selected = (!list.also.is_empty()).then(|| list.also.remove(0));
            } else if let Some(at) = list.also.iter().position(|i| *i == row.index) {
                list.also.remove(at);
            } else {
                list.also.push(row.index);
            }
        } else {
            list.selected = Some(row.index);
            list.also.clear();
        }
    }
    // Enter on the focused row jumps, as a double click does (U-23); the
    // click it also makes has already selected the row.
    let enter = response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    if (response.double_clicked() || enter) && failure.is_none() {
        actions.push(Action::JumpToCue(row.index));
    }
}

/// The size of a cue row's second line: what the cue does and when it
/// starts, large enough to read across a booth (U-29).
const META_SIZE: f32 = 12.0;

/// The room the length column takes beside the state.
const LENGTH_COLUMN: f32 = 52.0;

/// A cue row's height: two lines, and never less than a list row.
fn cue_row_height() -> f32 {
    let inset = theme::density().row_inset();
    theme::row_height().max(2.0 * inset + 14.0 + META_SIZE + 4.0)
}

/// Whether a paste this frame goes to a text field, not to the cue list
/// (D785). Only a focused text field takes it: a button or a row Tab left
/// focused (any widget with keyboard focus, which is all
/// `egui_wants_keyboard_input` asks) does nothing with text.
fn paste_belongs_to_a_field(ctx: &egui::Context) -> bool {
    ctx.text_edit_focused()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing;
    use anyhow::Result;

    #[test]
    fn a_skipped_row_says_why_without_calling_a_set_aside_scene_a_compile_failure() {
        let aside = "03-kaleido-tunnel was set aside after the graphics context was lost while it was being prepared; the show goes on with the next cue";
        let hung = "04-x hung the GPU in an earlier run and was skipped; the show goes on with the next cue";
        assert!(
            skip_detail(aside).contains("lost graphics context")
                && !skip_detail(aside).contains("compile"),
            "set aside: {}",
            skip_detail(aside)
        );
        assert!(
            skip_detail(hung).contains("earlier run") && !skip_detail(hung).contains("compile"),
            "hung: {}",
            skip_detail(hung)
        );
        assert!(
            skip_detail("main.glsl:3: unknown identifier").contains("failed to compile"),
            "a compile error keeps its words"
        );
    }

    #[test]
    fn a_paste_goes_to_the_list_unless_a_text_field_has_the_focus() -> Result<()> {
        let ctx = egui::Context::default();
        let size = egui::vec2(400.0, 200.0);
        let mut text = String::new();
        // Draws a button and a text field, giving `focus` the keyboard
        // first; returns their ids.
        let mut frame = |focus: Option<egui::Id>| {
            if let Some(id) = focus {
                ctx.memory_mut(|m| m.request_focus(id));
            }
            let mut ids = (egui::Id::NULL, egui::Id::NULL);
            testing::run(&ctx, testing::input(size, Vec::new()), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ids = (ui.button("Play").id, ui.text_edit_singleline(&mut text).id);
                });
            });
            ids
        };
        let (button, field) = frame(None);
        assert!(!paste_belongs_to_a_field(&ctx), "nothing focused");
        frame(Some(button));
        frame(None);
        assert!(
            ctx.egui_wants_keyboard_input(),
            "the button has the keyboard focus"
        );
        assert!(
            !paste_belongs_to_a_field(&ctx),
            "a focused button does not take a paste: the list does"
        );
        frame(Some(field));
        frame(None);
        assert!(
            paste_belongs_to_a_field(&ctx),
            "a focused text field takes it"
        );
        Ok(())
    }
}

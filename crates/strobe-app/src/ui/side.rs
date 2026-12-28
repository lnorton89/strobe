// ============================================================================
// Module:       strobe_app::ui::side
// Description:  The persistent side panel: the live preview, the status strip
//               under it, and the Playlist, Controls, Presets and Edit
//               icon tabs.
//
// Dependencies: egui; super::{chrome, inspector, model, perform, playlist,
//               presets, theme, widgets, icon}, crate::{icon, workspace}
// ============================================================================

//! The side panel (UI_DESIGN section 7, D283).
//!
//! Synesthesia keeps one column on the right of every view: one preview, a
//! status strip, and icon tabs for the playlist, the controls and the
//! edit panel. Strobe's side panel is that column, drawn from the same
//! model every other pane reads:
//!
//! ```text
//! +--------------------------------+
//! |          PREVIEW (16:9)        |
//! | [out][full] * 60 fps ===== [cam]|
//! | FAV [1][2][3][4][5][6][7][8]   |
//! |  LIST  |  CTRL  |  PRESET | EDIT|
//! | (the tab's body, scrolling)    |
//! +--------------------------------+
//! ```
//!
//! While the Editor is the main view there is a fifth tab, *Assistant*, the
//! chat about the open scene's code (D1360). Elsewhere it is not drawn, so
//! performing keeps the four; a saved choice of it shows Controls there.
//!
//! - The **preview** is the scene's own output texture, fitted to the
//!   panel's width ([`super::perform::preview_in`]), with the LIVE,
//!   BLACKOUT and output-hidden badges the large preview has. A panel too
//!   short to give it [`PREVIEW_MIN`] leaves it out, so a drawer in a
//!   small window still has room for the tab's body.
//! - The **status strip** answers the stage questions in one glance, in
//!   Synesthesia's order: the output window's two buttons, the frame rate
//!   with a dot (green while the output keeps up), a horizontal audio level
//!   bar (a meter, not a word) with the tempo, and the snapshot button,
//!   which keeps the live frame as the scene's picture.
//! - The **fav slots** (D176) are under the strip, in reach from every
//!   tab, as Synesthesia keeps them; a panel shorter than [`FAVS_ABOVE`]
//!   moves them to the top of the Presets tab.
//! - The **tabs** are icons, with their names in tooltips and, when the
//!   panel is wide, beside them. *Playlist* is the loaded show's cue list
//!   with a jump on double-click, and a button to the LIST view for editing.
//!   *Controls* is the scene's controls by group, then the output-wide meta
//!   group. *Presets* is the preset row and the preset list. *Edit* is the scene's tags, picture, media and Generate
//!   controls, and the way to the Editor.
//!
//! The panel is [`Pane::Inspector`] in
//! the pane model: open, it is docked or a drawer; closed, the shell draws a
//! handle strip that reopens it. The tab is the operator's and is saved.
//!
//! While the main view is the library on its Controls page (D291) and the
//! panel is docked beside it, the controls are there, large, and the panel
//! does not draw them twice: its Controls tab is dimmed and, if it was the
//! chosen one, the panel shows Presets until the main view goes back to
//! Scenes. The saved choice is not changed. A drawer covers the main view,
//! so it keeps its Controls tab.

use super::chrome::Readouts;
use super::icon as icons;
use super::model::{Action, Model};
use super::theme::{self, SPACE_SM, SPACE_XS};
use super::widgets;
use super::{assistant, inspector, perform, playlist, presets};
use crate::icon::Icon;
use crate::palette::Palette;
use crate::workspace::{Dock, Pane};
use egui::{Align, Layout, Sense, Ui, UiBuilder, Vec2};

/// The side panel's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SideTab {
    /// The loaded playlist's cues.
    Playlist,
    /// The playing scene's controls and the meta group.
    #[default]
    Controls,
    /// The fav slots and the scene's presets.
    Presets,
    /// The scene's tags, picture, media, Generate and the Editor. Shown as
    /// SCENE: the rail's EDIT is the code editor itself.
    Edit,
    /// The Editor assistant's chat, offered while the Editor is shown.
    Assistant,
}

impl SideTab {
    /// Every tab, in the order the bar shows them.
    pub const ALL: [Self; 5] = [
        Self::Playlist,
        Self::Controls,
        Self::Presets,
        Self::Edit,
        Self::Assistant,
    ];

    /// The tabs offered away from the Editor.
    pub const PERFORM: [Self; 4] = [Self::Playlist, Self::Controls, Self::Presets, Self::Edit];

    /// The name saved in the preferences file.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Playlist => "playlist",
            Self::Controls => "controls",
            Self::Presets => "presets",
            Self::Edit => "edit",
            Self::Assistant => "assistant",
        }
    }

    /// The tab saved as `key`; `None` for a name this build does not know.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.key() == key)
    }

    /// The tab's caption beside its icon in a wide panel.
    pub const fn caption(self) -> &'static str {
        match self {
            Self::Playlist => "PLAYLIST",
            Self::Controls => "CONTROLS",
            Self::Presets => "PRESETS",
            Self::Edit => "SCENE",
            Self::Assistant => "ASSISTANT",
        }
    }

    /// What the tab is for, as its tooltip says it.
    pub const fn tooltip(self) -> &'static str {
        match self {
            Self::Playlist => "Playlist: the loaded show's cues",
            Self::Controls => "Controls: the playing scene's controls",
            Self::Presets => "Presets: fav slots and the scene's saved looks",
            Self::Edit => "Scene: its tags, picture and media, Generate controls, and the Editor",
            Self::Assistant => "Assistant: ask a model about the code in the Editor",
        }
    }

    /// The tab's icon.
    pub const fn icon(self) -> Icon {
        match self {
            Self::Playlist => Icon::Playlist,
            Self::Controls => Icon::Controls,
            Self::Presets => Icon::Star,
            Self::Edit => Icon::Info,
            Self::Assistant => Icon::Chat,
        }
    }
}

/// The largest share of the panel's height the preview takes, so the tabs
/// keep room in a short window.
const PREVIEW_SHARE: f32 = 0.38;

/// A panel shorter than this (a 1366x768 laptop's) gives the preview a
/// smaller share, so the Controls tab keeps six rows in view (U-26).
const SHORT_PANEL: f32 = 640.0;

/// The preview's share of a [`SHORT_PANEL`].
const PREVIEW_SHARE_SHORT: f32 = 0.24;

/// The tallest the preview is drawn in a panel `available` high.
fn preview_cap(available: f32) -> f32 {
    let share = if available < SHORT_PANEL {
        PREVIEW_SHARE_SHORT
    } else {
        PREVIEW_SHARE
    };
    available * share
}

/// The shortest the preview is drawn: enough to tell a scene from black.
/// A panel too short to give it this much at [`PREVIEW_SHARE`] leaves it
/// out.
const PREVIEW_MIN: f32 = 64.0;

/// The least height the panel needs to keep the fav slots above the tabs.
/// Below it they are the top of the Presets tab (D283).
const FAVS_ABOVE: f32 = SHORT_PANEL;

/// The height of the status strip.
const STRIP_HEIGHT: f32 = 26.0;

/// Below this panel width the status strip drops the BPM.
const TIGHT: f32 = 300.0;

/// Below this panel width the tabs are icons alone.
const LABELLED: f32 = 400.0;

/// Draws the panel's contents. `docked` is whether the panel sits beside
/// the main view rather than over it as a drawer.
pub fn show(
    ui: &mut Ui,
    model: &mut Model<'_>,
    readouts: &Readouts,
    theme: &Palette,
    actions: &mut Vec<Action>,
    docked: bool,
) {
    // The fav slots sit above the tabs, in reach from every tab, while the
    // panel is tall enough to keep room for the tab's body; in a shorter
    // one they are the top of the Presets tab.
    let favs_above = ui.available_height() >= FAVS_ABOVE;
    // A drawer in a short window has no room for both the picture and the
    // tab's body: the controls win, and PLAY still has the picture.
    // The chat needs the height: it takes the smaller picture at any size.
    let editing = model.ui.panes.shown_in(Dock::Main) == Some(Pane::Editor);
    let height = if editing && model.ui.side_tab == SideTab::Assistant {
        ui.available_height() * PREVIEW_SHARE_SHORT
    } else {
        preview_cap(ui.available_height())
    };
    if height >= PREVIEW_MIN {
        preview(ui, model, theme, actions, height);
        ui.add_space(SPACE_XS);
    }
    status_strip(ui, model, readouts, theme, actions);
    ui.add_space(SPACE_XS);
    if favs_above {
        presets::fav_row(ui, model, theme, actions);
        ui.add_space(SPACE_XS);
    }
    // The controls are in the main view beside the panel: it shows the
    // presets rather than the same controls again (D291). A drawer covers
    // the main view, so it keeps its own Controls tab.
    let controls_in_main = docked && model.ui.controls_in_main();
    let chosen = if model.ui.side_tab == SideTab::Assistant && !editing {
        SideTab::Controls
    } else {
        model.ui.side_tab
    };
    let shown = if controls_in_main && chosen == SideTab::Controls {
        SideTab::Presets
    } else {
        chosen
    };
    let tabs: &[SideTab] = if editing {
        &SideTab::ALL
    } else {
        &SideTab::PERFORM
    };
    tab_bar(ui, model, tabs, shown, controls_in_main);
    ui.add_space(SPACE_SM);
    match shown {
        SideTab::Playlist => playlist_tab(ui, model, theme, actions),
        SideTab::Controls => inspector::show(ui, model, theme, actions, inspector::Part::Controls),
        SideTab::Presets => presets_tab(ui, model, theme, actions, !favs_above),
        SideTab::Edit => inspector::show(ui, model, theme, actions, inspector::Part::Edit),
        SideTab::Assistant => assistant::show(ui, model, theme, actions),
    }
}

/// The preview, 16:9 at the panel's width, at most `cap` high so the tabs
/// keep room.
fn preview(
    ui: &mut Ui,
    model: &mut Model<'_>,
    theme: &Palette,
    actions: &mut Vec<Action>,
    cap: f32,
) {
    let width = ui.available_width();
    let height = (width * 9.0 / 16.0).min(cap);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        // PLAY's large picture has the Show output button (D476).
        let offer = model.ui.panes.shown_in(Dock::Main).is_some();
        perform::preview_in(ui, model, theme, actions, true, offer);
    });
}

/// The status strip, in Synesthesia's order: the output and fullscreen
/// buttons, the frame rate with its dot, the audio level bar and the tempo,
/// and the snapshot button.
fn status_strip(
    ui: &mut Ui,
    model: &mut Model<'_>,
    readouts: &Readouts,
    theme: &Palette,
    actions: &mut Vec<Action>,
) {
    let tight = ui.available_width() < TIGHT;
    ui.horizontal(|ui| {
        ui.set_height(STRIP_HEIGHT);
        let visible = model.output_visible;
        if widgets::icon_button(
            ui,
            theme,
            Icon::Output,
            if visible {
                "Hide the output window. The scene keeps rendering."
            } else {
                "Show the output window"
            },
        )
        .clicked()
        {
            actions.push(Action::SetOutputVisible(!visible));
        }
        if widgets::icon_button(
            ui,
            theme,
            Icon::Fullscreen,
            "Fullscreen on the chosen monitor; shows the output if it is hidden (F11)",
        )
        .clicked()
        {
            actions.push(Action::ToggleFullscreen);
        }
        pause_buttons(ui, model, theme, actions);
        fps_reading(ui, model, readouts, theme);
        // The snapshot keeps its place at the right edge; the level bar
        // takes what is left between.
        let reserve = SNAPSHOT + ui.spacing().item_spacing.x + if tight { 0.0 } else { BPM_ROOM };
        audio_reading(ui, model, readouts, theme, tight, reserve);
        // Not a scene of Synesthesia's: its folder is not written.
        let playing = model
            .playing
            .and_then(|index| model.library.entries.get(index));
        let can = playing.is_some_and(|entry| !entry.read_only());
        let tip = match playing {
            None => "Snapshot: load a scene first",
            Some(entry) if entry.read_only() => {
                "Snapshot: this scene is Synesthesia's own and read-only. Copy it to your library first."
            }
            Some(_) => {
                "Snapshot: keep what is on screen now as this scene's picture in the library"
            }
        };
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled_ui(can, |ui| {
                if widgets::icon_button(ui, theme, Icon::Camera, tip).clicked() {
                    actions.push(Action::CaptureThumbnail);
                }
            })
            .response
            .on_disabled_hover_text(tip);
        });
    });
}

/// Pause, or Resume and Step while paused (D1342). None with a playlist
/// loaded, whose control is Hold, or with no scene playing.
fn pause_buttons(ui: &mut Ui, model: &Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let paused = model.transport.paused;
    if !paused && (model.transport.cue.is_some() || model.playing.is_none()) {
        return;
    }
    let (icon, tip) = if paused {
        (
            Icon::Play,
            "Resume the scene (P; Ctrl+Shift+Space while typing)",
        )
    } else {
        (
            Icon::Pause,
            "Pause the scene: the output stays on this frame (P; Ctrl+Shift+Space while typing)",
        )
    };
    if widgets::icon_button(ui, theme, icon, tip).clicked() {
        actions.push(Action::TogglePause);
    }
    if paused
        && widgets::icon_button(
            ui,
            theme,
            Icon::ChevronRight,
            "Step one frame (O; Ctrl+Shift+O while typing)",
        )
        .clicked()
    {
        actions.push(Action::StepFrame);
    }
}

/// The width the snapshot button takes, and the room kept for the tempo.
const SNAPSHOT: f32 = 28.0;
const BPM_ROOM: f32 = 60.0;

/// A dot and the frame rate: green while the output keeps up.
fn fps_reading(ui: &mut Ui, model: &Model<'_>, readouts: &Readouts, theme: &Palette) {
    let fps = model.stats.fps();
    let colour = if fps >= 50.0 {
        theme.success
    } else if fps >= 25.0 {
        theme.warning
    } else {
        theme.text_faint
    };
    let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    ui.painter()
        .circle_filled(dot.center(), 3.5, theme::rgb(colour));
    ui.label(
        egui::RichText::new(readouts.fps())
            .small()
            .color(theme::rgb(theme.text_muted)),
    )
    .on_hover_text("Output frame rate");
}

/// The audio icon, a level bar that fills the room left after `reserve`,
/// and the tempo.
fn audio_reading(
    ui: &mut Ui,
    model: &Model<'_>,
    readouts: &Readouts,
    theme: &Palette,
    tight: bool,
    reserve: f32,
) {
    let audio = &model.audio;
    let heard = audio.live && audio.playing;
    let colour = if heard {
        theme.success
    } else if audio.live {
        theme.text_faint
    } else if audio.can_capture {
        theme.warning
    } else {
        theme.text_faint
    };
    ui.add_space(SPACE_XS);
    icons::show(ui, Icon::Audio, icons::DISCLOSURE + 2.0, theme::rgb(colour));
    let level = audio_level(audio.input_rms);
    let room = (ui.available_width() - reserve - icons::DISCLOSURE).max(0.0);
    let meter_width = room.clamp(24.0, 220.0);
    let fill = if heard {
        theme.accent
    } else {
        theme.text_faint
    };
    // The tooltip's words are built only while it shows.
    widgets::meter(ui, theme, level, fill, meter_width).on_hover_ui(|ui| {
        ui.label(format!("{}. The bar is the input level.", audio.source));
    });
    if !tight {
        ui.label(
            egui::RichText::new(readouts.bpm())
                .small()
                .color(theme::rgb(theme.text_muted)),
        )
        .on_hover_text("Tempo from the audio input, or the last tap (T)");
    }
}

/// An input RMS as a meter fraction: logarithmic, so a quiet room and a
/// loud one both move the bar, and silence is empty.
pub fn audio_level(rms: f32) -> f32 {
    if !rms.is_finite() || rms <= 0.0 {
        return 0.0;
    }
    // -60 dB is empty, 0 dB is full.
    let db = 20.0 * rms.log10();
    ((db + 60.0) / 60.0).clamp(0.0, 1.0)
}

/// The tab bar: M3 secondary tabs in equal cells, each with its icon. The
/// names are in the tooltips, and beside the icons when the panel is wide
/// enough for them. With `controls_in_main` the Controls tab is disabled:
/// the main view has them (D291).
fn tab_bar(
    ui: &mut Ui,
    model: &mut Model<'_>,
    offered: &[SideTab],
    shown: SideTab,
    controls_in_main: bool,
) {
    let width = ui.available_width();
    // Each tab needs the room one of the four had.
    let labelled = width >= LABELLED * offered.len() as f32 / SideTab::PERFORM.len() as f32;
    let mut index = offered.iter().position(|tab| *tab == shown).unwrap_or(0);
    let before = index;
    let mut tabs = egui_material3::MaterialTabs::secondary(&mut index).id_salt("side-tabs");
    let tooltip = |tab: SideTab| {
        if controls_in_main && tab == SideTab::Controls {
            "Controls: shown large in the main view now. Open another view to have them here."
        } else {
            tab.tooltip()
        }
    };
    for tab in offered.iter().copied() {
        let elsewhere = controls_in_main && tab == SideTab::Controls;
        let (name, _) = super::m3::symbol(tab.icon());
        let label = if labelled { tab.caption() } else { "" };
        tabs = tabs.item(
            egui_material3::TabItem::new(label)
                .icon(name)
                .tooltip(tooltip(tab))
                .accessible_label(tab.caption())
                .enabled(!elsewhere),
        );
    }
    let response = ui.add(tabs);
    // Each tab shows its own tooltip; the help bar says the hovered one's
    // too, picked by where the pointer is within the row.
    if response.hovered()
        && let Some(pos) = ui.ctx().pointer_hover_pos()
    {
        let cell = response.rect.width() / offered.len() as f32;
        let hovered = ((pos.x - response.rect.left()) / cell).floor().max(0.0) as usize;
        if let Some(tab) = offered.get(hovered) {
            super::help::say(tooltip(*tab));
        }
    }
    if index != before
        && let Some(tab) = offered.get(index)
    {
        model.ui.side_tab = *tab;
    }
}

/// The Playlist tab: the loaded show's cues, and the way to the LIST view.
fn playlist_tab(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let Some(show) = model.playlist.show else {
        let mut open = false;
        widgets::empty_state_with(
            ui,
            theme,
            Icon::Playlist,
            "No playlist loaded",
            "Open Playlist to load or build one. Without one, Next and Previous step through the library.",
            |ui| {
                open = widgets::button(ui, theme, Some(Icon::Playlist), "Open Playlist").clicked();
            },
        );
        if open {
            model.ui.panes.open(Pane::Playlist);
        }
        return;
    };
    let rows = show.rows().len();
    ui.horizontal(|ui| {
        let name = widgets::truncated(
            ui,
            show.name(),
            egui::TextStyle::Body.resolve(ui.style()),
            theme.text,
            (ui.available_width() - 120.0).max(60.0),
        );
        let (rect, response) = ui.allocate_exact_size(name.size(), Sense::hover());
        ui.painter().galley(rect.min, name, theme::rgb(theme.text));
        response.on_hover_ui(|ui| {
            ui.label(format!("{rows} cues. Double-click a cue to jump to it."));
        });
        let dirty = model.playlist.ui.dirty;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::button(ui, theme, Some(Icon::Playlist), "Edit")
                .on_hover_text("Open the Playlist view: cue settings, Generate and Save")
                .clicked()
            {
                model.ui.panes.open(Pane::Playlist);
            }
            // A scene dropped on this list is an edit too (D224, D714).
            if dirty {
                playlist::unsaved_chip(ui, theme);
            }
        });
    });
    ui.add_space(SPACE_XS);
    // The LIST view may draw the same list in the same frame: its ids are
    // kept apart here.
    ui.push_id("side-playlist", |ui| {
        playlist::timeline(ui, model, show, theme, actions);
    });
}

/// The Presets tab: the fav slots when the panel is too short to keep them
/// above the tabs (`favs`), the preset row, then every preset as a row to
/// recall.
fn presets_tab(
    ui: &mut Ui,
    model: &mut Model<'_>,
    theme: &Palette,
    actions: &mut Vec<Action>,
    favs: bool,
) {
    // The fav slots first: they hold scenes, so they are there with or
    // without a playing one.
    if favs {
        presets::fav_row(ui, model, theme, actions);
        ui.add_space(SPACE_SM);
    }
    if model.controls.is_none() {
        widgets::empty_state(
            ui,
            theme,
            Icon::Star,
            "No scene playing",
            "Presets belong to a scene. Click one in the library to make it live.",
        );
        return;
    }
    let names = model.remote.presets;
    let active = model.remote.active_preset.map(str::to_string);
    presets::disarm_unless(model, active.as_deref());
    // The controls have moved off the active preset's look (U-20, D968).
    let modified = match (&model.ui.preset_baseline, model.controls.as_deref()) {
        (Some((preset, saved)), Some(bank)) if Some(preset.as_str()) == active.as_deref() => {
            saved.differs_from(bank)
        }
        _ => false,
    };
    egui::ScrollArea::vertical()
        .id_salt("side-presets")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut armed = false;
            card(ui, theme, "Presets", names.len(), |ui| {
                if names.is_empty() {
                    ui.label(
                        egui::RichText::new(
                            "None saved for this scene yet. Set the controls, then save them \
                             below.",
                        )
                        .font(theme::description_font())
                        .color(theme::rgb(theme.text_muted)),
                    );
                    return;
                }
                for name in names {
                    let is_active = active.as_deref() == Some(name.as_str());
                    if preset_entry(
                        ui,
                        model,
                        theme,
                        actions,
                        name,
                        (is_active, modified && is_active),
                    ) {
                        armed = true;
                    }
                }
            });
            if armed {
                ui.label(
                    egui::RichText::new("Click the cross again to delete the preset.")
                        .font(theme::description_font())
                        .color(theme::rgb(theme.warning)),
                );
                ui.add_space(SPACE_XS);
            }
            card(ui, theme, "Save the controls", 0, |ui| {
                presets::save_row(ui, model, theme, actions);
            });
        });
}

/// A card for the Presets tab: a title in the group headers' capitals, a
/// count beside it when there is one, and `body` under it.
fn card(ui: &mut Ui, theme: &Palette, title: &str, count: usize, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(theme::rgb(theme.raised))
        .stroke(egui::Stroke::new(1.0, theme::rgb(theme.border)))
        .corner_radius(egui::CornerRadius::same(theme::radius_lg()))
        .inner_margin(theme::margin(SPACE_SM))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(title.to_uppercase())
                        .size(11.0)
                        .color(theme::rgb(theme.text)),
                );
                if count > 0 {
                    ui.label(
                        egui::RichText::new(count.to_string())
                            .size(10.0)
                            .color(theme::rgb(theme.text_faint)),
                    );
                }
            });
            ui.add_space(SPACE_XS);
            body(ui);
        });
    ui.add_space(SPACE_SM);
}

/// The room the Revert button takes in an active, modified preset row.
const REVERT_WIDTH: f32 = 64.0;

/// One preset's row: a click recalls it; the active one is marked and has
/// its delete cross. Returns whether that cross is armed.
fn preset_entry(
    ui: &mut Ui,
    model: &mut Model<'_>,
    theme: &Palette,
    actions: &mut Vec<Action>,
    name: &str,
    (is_active, modified): (bool, bool),
) -> bool {
    let width = ui.available_width();
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, theme::row_height() * 0.75), Sense::click());
    let id = egui::Id::unique(("preset-row", name));
    let fill = widgets::selection_fill(ui, theme, id, is_active, response.hovered(), theme.raised);
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(theme::radius()), fill);
    if is_active {
        widgets::accent_bar(
            ui,
            ui.painter(),
            id,
            rect,
            widgets::Bar::Inset,
            theme.accent,
        );
    }
    let colour = if is_active { theme.accent } else { theme.text };
    let cross = match (is_active, modified) {
        (false, _) => 0.0,
        (true, false) => 32.0,
        (true, true) => 32.0 + REVERT_WIDTH,
    };
    // A dot before the name says the controls are off the saved look.
    let dot = if modified { 12.0 } else { 0.0 };
    if modified {
        ui.painter().circle_filled(
            egui::pos2(rect.left() + SPACE_SM + SPACE_XS + 3.0, rect.center().y),
            3.0,
            theme::rgb(theme.warning),
        );
    }
    let galley = widgets::truncated(
        ui,
        name,
        egui::TextStyle::Body.resolve(ui.style()),
        colour,
        width - SPACE_SM * 3.0 - cross - dot,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + SPACE_SM + SPACE_XS + dot,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        theme::rgb(colour),
    );
    widgets::accessible(
        ui,
        &response,
        egui::Role::ListBoxOption,
        name,
        Some(is_active),
        egui::CornerRadius::same(theme::radius()),
    );
    let mut armed = false;
    if is_active {
        // Over the row's right end; it takes its click before the row.
        let place = egui::Rect::from_min_max(
            egui::pos2(rect.right() - cross, rect.top()),
            rect.right_bottom(),
        );
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(place)
                .layout(Layout::right_to_left(Align::Center)),
            |ui| {
                armed = presets::delete_button(ui, model, theme, actions, name);
                if modified
                    && widgets::button(ui, theme, None, "Revert")
                        .on_hover_text(
                            "Revert to preset: put the controls back to this preset's values. \
                             Ctrl+Z undoes it.",
                        )
                        .clicked()
                {
                    actions.push(Action::RecallPreset(name.to_string()));
                }
            },
        );
    }
    if response
        .on_hover_text("Recall this preset: the controls ease to its values")
        .clicked()
        && !is_active
    {
        actions.push(Action::RecallPreset(name.to_string()));
    }
    armed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_audio_level_is_logarithmic_and_bounded() {
        assert_eq!(audio_level(0.0), 0.0, "silence");
        assert_eq!(audio_level(f32::NAN), 0.0, "nonsense");
        assert_eq!(audio_level(2.0), 1.0, "clipped");
        let quiet = audio_level(0.01);
        let loud = audio_level(0.1);
        assert!(quiet > 0.0 && quiet < loud && loud < 1.0, "{quiet} {loud}");
    }

    #[test]
    fn a_laptops_panel_gives_the_controls_more_than_the_picture() {
        // About what the panel measures under the title bar and transport
        // at 1366x768.
        let panel = 560.0;
        assert!(
            preview_cap(panel) <= panel * 0.25,
            "the preview takes a quarter of a short panel at most"
        );
        assert!(
            panel < FAVS_ABOVE,
            "and the fav slots fold into the Presets tab there"
        );
        assert!(
            preview_cap(900.0) > 900.0 * 0.3,
            "a tall panel keeps the larger picture"
        );
    }

    #[test]
    fn side_tab_keys_round_trip() {
        for tab in SideTab::ALL {
            assert_eq!(SideTab::from_key(tab.key()), Some(tab), "{tab:?}");
        }
        assert_eq!(SideTab::from_key("nope"), None, "unknown key");
    }
}

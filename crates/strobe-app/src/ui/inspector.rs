// ============================================================================
// Module:       strobe_app::ui::inspector
// Description:  The Controls and Edit tabs of the side panel: the playing
//               scene's controls, grouped by UI_GROUP, with per-group default
//               and random, then the output-wide meta group; and its tags,
//               picture, media and Generate controls.
//
// Dependencies: egui; strobe-scene (ControlBank); strobe-io (MacroSet,
//               Engine and BankId for the rows' mapping marks);
//               super::{control_layout, controls, model, theme, widgets,
//               state}, crate::script
// ============================================================================

//! The control inspector (UI_DESIGN sections 9 to 11, UI_IMPLEMENTATION_PLAN
//! section 10).
//!
//! The inspector is *generated* from the scene's `ControlDef`s: nothing here
//! knows what a control is called or what range it has, and there is no
//! second taxonomy. Groups come from `UI_GROUP`, in the order a scene
//! declares them, ungrouped controls first.
//!
//! Each group has a header with a disclosure chevron (collapse state is the
//! operator's and is saved), and two small actions that act on the group
//! only: *default* (every control in the group eases back to its default,
//! and a bang is left alone) and *random* (every control in the group moves
//! to a random point in its range). Descriptions stay in tooltips until
//! asked for; there is no four-button toolbar beside every control.
//!
//! States: no scene ("Pick a scene"), a scene with no controls, a script
//! that is running, faulted or disabled (visible here without opening the
//! console).
//!
//! It draws two tabs of the side panel (D283), chosen by [`Part`]: the
//! panel draws the preview, the status strip and the tab bar above it, and
//! this draws from the scene's title down. *Controls* is the script's state
//! and the groups; *Edit* is the scene's tags and picture, its media,
//! Generate controls, and the button to the Editor.
//!
//! It also draws the library view's **Controls page** (D291), [`Part::Page`]:
//! the same sections, the same widgets and the same writes as the Controls
//! tab, laid out for the main view, with the rows drawn at
//! [`controls::Scale::Touch`].
//!
//! **Sections and columns (D820).** The controls are laid out by
//! [`super::control_layout`]: a section per `UI_GROUP`, and the ungrouped
//! controls sorted by kind (Sliders, Switches and triggers, Colours, Lists,
//! XY pads) when there are many of them or the scene names no groups. Each
//! section is a filled card with its header, collapsed per scene. The
//! sections flow into columns, one or two in the side panel and up to three
//! on the page, each to the column the cached placement chose; toggles,
//! bangs and colours pack into a grid of cells. The layout is rebuilt only
//! when the scene or the column width changes.
//!
//! **Generated controls live where they are missing (D488).** For a scene
//! with no controls a person wrote, the Controls tab and view offer
//! *Generate controls*, show the worker's progress and its review there, and
//! the review saves the kept controls into the scene itself (or as a copy,
//! or discards them). A scene with authored controls gets *Add generated
//! controls* in the Scene tab, as before (D202).
//!
//! Each section's header is D512's: a chevron, the name in capitals, the
//! count and the Default and Random actions over a hairline, now inside the
//! section's card (D820), whose surface sits between the panel and the
//! rows' raised bars. The output controls are a section of their own under
//! the scene's, a heading with Reset output and a rule, then a titled card
//! each (master, colour, mirror, audio, limit colours) in the same columns.

use super::control_layout::{self, CARD_PAD, Item, Layout, Section, Shape};
use super::control_undo;
use super::controls;
use super::form;
use super::icon as icons;
use super::model::{Action, GeneratePanel, MediaFrom, MediaPanel, Model};
use super::reactions::{self, Ask, Editing};
use super::tags;
use super::theme::{self, SPACE_MD, SPACE_SM, SPACE_XS};
use super::widgets::{self, Tone};
use crate::colour_palettes::Act;
use crate::generate::{Kept, Outcome, Review, Summary};
use crate::icon::Icon;
use crate::palette::Palette;
use crate::script::ScriptState;
use crate::workspace::Pane;
use egui::{Sense, Ui, Vec2};
use strobe_io::target::BankId;
use strobe_scene::control::{ControlBank, ControlKind};
use strobe_scene::live::Kind;
use strobe_scene::meta::PALETTE_GROUP;

/// Which half of the playing scene's panel is drawn (D283).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The Controls tab: the script's state, the scene's controls by
    /// group, then the output-wide meta group.
    Controls,
    /// The Edit tab: the scene's tags and picture, its media, Generate
    /// controls, and the way to the Editor.
    Edit,
    /// The library view's Controls page (D291): what the Controls tab
    /// shows, in columns and at touch size.
    Page,
}

/// Draws the tab's contents.
pub fn show(
    ui: &mut Ui,
    model: &mut Model<'_>,
    theme: &Palette,
    actions: &mut Vec<Action>,
    part: Part,
) {
    let has_scene = model.controls.is_some();
    // The deck strip's toggle points this pane at the staged scene (U-34).
    let staged_on = model.staged_controls.is_some();
    let page = part == Part::Page;
    let scale = if page {
        controls::Scale::Touch
    } else {
        controls::Scale::Panel
    };

    // Everything scrolls as one, so a short window (a drawer at 150% on a
    // small laptop, U-09) still reaches every control rather than losing
    // them under the scene's tags.
    let mut chosen_pins = (None, None);
    let mut chosen_learn: (Option<String>, Option<String>) = (None, None);
    egui::ScrollArea::vertical()
        .id_salt(if page {
            "controls-page-scroll"
        } else {
            "inspector-scroll"
        })
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if has_scene {
                ui.horizontal(|ui| {
                    if staged_on {
                        widgets::chip(ui, "STAGED", theme.info, theme.text_on_accent);
                    }
                    let title = if let Some(staged) = model.staged_controls.as_ref() {
                        staged.name
                    } else if model.scene_title.is_empty() {
                        model
                            .playing
                            .and_then(|i| model.library.entries.get(i))
                            .map_or("", |e| e.name.as_str())
                    } else {
                        model.scene_title
                    };
                    // The page's title is as large as a card's: the live
                    // scene is what the page is about.
                    let mut font = egui::TextStyle::Body.resolve(ui.style());
                    if page {
                        font.size += 3.0;
                    }
                    let galley = widgets::truncated(
                        ui,
                        title,
                        font,
                        theme.text,
                        (ui.available_width() - 36.0).max(40.0),
                    );
                    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
                    ui.painter()
                        .galley(rect.min, galley, theme::rgb(theme.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !staged_on
                            && widgets::icon_button(
                                ui,
                                theme,
                                Icon::Refresh,
                                "Reload the scene from disk. Control values are kept.",
                            )
                            .clicked()
                        {
                            actions.push(Action::Reload);
                        }
                    });
                });
            }
            if part == Part::Edit
                && let Some(entry) = model.playing.and_then(|i| model.library.entries.get(i))
            {
                let capture = |ui: &mut Ui| {
                    if widgets::button(ui, theme, None, "Use frame as picture")
                        .on_hover_text(
                            "Save what is on screen now as this scene's picture in the library \
                             (thumbnail.jpg in its folder)",
                        )
                        .clicked()
                    {
                        actions.push(Action::CaptureThumbnail);
                    }
                };
                let mut asked = Vec::new();
                tags::row(
                    ui,
                    theme,
                    tags::Place {
                        scene: &entry.name,
                        named: false,
                        read_only: entry.read_only().then_some(entry.dir.as_path()),
                    },
                    &entry.tags,
                    &mut model.ui.tag_draft,
                    capture,
                    &mut asked,
                );
                actions.append(&mut asked);
            }
            if part == Part::Edit {
                if let Some(media) = model.media {
                    media_row(
                        ui,
                        theme,
                        media,
                        (&mut model.ui.media_draft, &mut model.ui.live_list),
                        actions,
                    );
                }
                if has_scene && model.scene_transitions {
                    transitions_row(ui, theme, actions);
                }
                ui.add_space(SPACE_XS);
                if has_scene {
                    // A scene with no authored controls generates them on
                    // the Controls tab, where their absence shows (D488).
                    if model.generate.authored {
                        generate_strip(
                            ui,
                            theme,
                            model.generate,
                            &mut model.ui.generate_review,
                            actions,
                        );
                    }
                    if widgets::button(ui, theme, Some(Icon::Editor), "Open in Editor")
                        .on_hover_text("The scene's files, with Save and Save and reload")
                        .clicked()
                    {
                        actions.push(Action::OpenEditor(None));
                    }
                } else {
                    widgets::empty_state(
                        ui,
                        theme,
                        Icon::Editor,
                        "No scene playing",
                        "Tags, picture, media and the Editor belong to the playing scene. Click \
                         one in the library to make it live.",
                    );
                }
                return;
            }
            if let Some(state) = model.script {
                script_status(ui, theme, state, actions);
            }
            ui.add_space(SPACE_XS);

            // No controls a person wrote: generate them here, where their
            // absence is seen, review them and save them into the scene
            // (D488).
            if has_scene && !staged_on && !model.generate.authored {
                let empty = model
                    .controls
                    .as_deref()
                    .is_some_and(|bank| bank.defs().is_empty());
                let idle = model.generate.running.is_none() && model.generate.outcome.is_none();
                if empty && idle {
                    // Bounded, so the output controls under it follow it
                    // instead of waiting past a viewport of blank space and
                    // a scrollbar for nothing (U-28).
                    ui.scope(|ui| {
                    ui.set_max_height(EMPTY_BLOCK_HEIGHT);
                    widgets::empty_state_with(
                        ui,
                        theme,
                        Icon::Controls,
                        "This scene has no controls",
                        "Generate controls measures its numbers in the background, while the show \
                         plays, and proposes some. Keep the ones you like and save them into the \
                         scene.",
                        |ui| {
                            if widgets::primary_button(ui, theme, "Generate controls").clicked() {
                                actions.push(Action::GenerateControls);
                            }
                        },
                    );
                    });
                } else {
                    generate_strip(
                        ui,
                        theme,
                        model.generate,
                        &mut model.ui.generate_review,
                        actions,
                    );
                }
            }

            // Which controls already have a pinned macro, for the rows' pin
            // menu (D210).
            let pinned =
                super::cache::pinned_names(&model.remote.remote.engine.macros, pinned_names);
            let none = Vec::new();
            // Macros and mappings are the live scene's: the staged scene's
            // rows carry neither until it is taken (U-34).
            let (pinned_scene, pinned_meta) =
                (if staged_on { &none } else { &pinned.0 }, &pinned.1);
            // And which mappings drive each control, for the rows' marks
            // (D563).
            let engine = &model.remote.remote.engine;
            let scene_marks = if staged_on {
                Default::default()
            } else {
                mapping_marks(engine, BankId::Scene, model.controls.as_deref())
            };
            let meta_marks = mapping_marks(engine, BankId::Meta, model.meta.as_deref());
            let shown_bank = match model.staged_controls.as_ref() {
                Some(staged) => Some(&*staged.bank),
                None => model.controls.as_deref(),
            };
            let editing = (
                Editing::index_in(model.ui.reacting, shown_bank),
                Editing::index_in(model.ui.reacting, model.meta.as_deref()),
            );
            let mut scene_pins = controls::Extras {
                pinned: pinned_scene,
                chosen: None,
                learn: None,
                react: None,
                editing: editing.0,
                marks: &scene_marks,
                palettes: None,
            };
            let mut meta_pins = controls::Extras {
                pinned: pinned_meta,
                chosen: None,
                learn: None,
                react: None,
                editing: editing.1,
                marks: &meta_marks,
                palettes: None,
            };
            // The folder's full path, so two libraries' folders of one name
            // keep their own (D820); its name where the path is not UTF-8,
            // and the title for a scene from outside the library.
            let scene_key = match model.staged_controls.as_ref() {
                Some(staged) => scene_key(model, Some(staged.index)),
                None => live_scene_key(model),
            };
            meta_pins.palettes = Some(super::palettes::Panel {
                palettes: &mut *model.palettes,
                chosen: model.palette,
                picking: model.picking,
                asked: None,
            });
            let ui_state = &mut *model.ui;
            let meta = model.meta.as_deref_mut();
            if staged_on {
                ui.label(
                    egui::RichText::new(
                        "The staged scene's controls. Mappings and macros stay on the live \
                         scene until it is taken.",
                    )
                    .small()
                    .color(theme::rgb(theme.text_muted)),
                );
            }
            let shown = match model.staged_controls.as_mut() {
                Some(staged) => Some(&mut *staged.bank),
                None => model.controls.as_deref_mut(),
            };
            match shown {
                Some(bank) if !bank.defs().is_empty() => {
                    groups(
                        ui,
                        theme,
                        bank,
                        meta,
                        ui_state,
                        &mut scene_pins,
                        &mut meta_pins,
                        (scale, scene_key),
                    );
                }
                Some(_) => {
                    // The empty state and Generate controls are above.
                    if let Some(meta) = meta {
                        let mut layouts = std::mem::take(&mut ui_state.control_layouts);
                        let (_, meta_layout) = layouts.pair(scale);
                        meta_section(
                            ui,
                            theme,
                            meta,
                            ui_state,
                            meta_layout,
                            &mut meta_pins,
                            scale,
                        );
                        ui_state.control_layouts = layouts;
                    }
                }
                None => {
                    // A way on, not just a sentence (U-28): the side panel
                    // gets the short wording.
                    let detail = if page {
                        "Click a scene in the library to make it live; its controls appear here."
                    } else {
                        "Pick a scene to see its controls."
                    };
                    // The library is already beside the panel: the button would
                    // do nothing (D1154).
                    let there = ui_state.panes.shown_in(crate::workspace::Dock::Main)
                        == Some(Pane::Browser);
                    widgets::empty_state_with(
                        ui,
                        theme,
                        Icon::Library,
                        "No scene playing",
                        detail,
                        |ui| {
                            if !there
                                && widgets::primary_button(ui, theme, "Open library").clicked()
                            {
                                ui_state.panes.open(Pane::Browser);
                            }
                        },
                    );
                }
            }
            chosen_pins = (scene_pins.chosen.take(), meta_pins.chosen.take());
            chosen_learn = (scene_pins.learn.take(), meta_pins.learn.take());
            actions.extend(meta_pins.palettes.take().and_then(|panel| panel.asked));
            if staged_on {
                // Pins and learn name live controls; a staged row's name is
                // not one of them until the scene is taken.
                chosen_pins.0 = None;
                chosen_learn.0 = None;
            }
        });
    // "Map to MIDI, gamepad or OSC" from a row's menu arms learn for that control
    // (U-19); the title bar shows it in every view.
    arm_learn(&mut model.remote.remote.engine, chosen_learn);
    let (scene_chosen, meta_chosen) = chosen_pins;
    for (chosen, meta) in [(scene_chosen, false), (meta_chosen, true)] {
        if let Some((name, pin)) = chosen {
            actions.push(Action::PinMacro { name, meta, pin });
        }
    }
}

/// The key the live scene's Undo and folded groups are kept under.
pub fn live_scene_key<'a>(model: &Model<'a>) -> &'a str {
    scene_key(model, model.playing)
}

fn scene_key<'a>(model: &Model<'a>, index: Option<usize>) -> &'a str {
    index
        .and_then(|i| model.library.entries.get(i))
        .map_or(model.scene_title, |e| {
            e.dir.to_str().unwrap_or(e.name.as_str())
        })
}

/// Arms learn for the control a row's menu chose: the scene's, else the
/// meta bank's (U-19).
fn arm_learn(engine: &mut strobe_io::Engine, chosen: (Option<String>, Option<String>)) {
    match chosen {
        (Some(name), _) => engine.arm_new(strobe_io::Target::control(&name)),
        (None, Some(name)) => engine.arm_new(strobe_io::Target::meta(&name)),
        (None, None) => {}
    }
}

/// What the playing scene shows behind `syn_Media`, where that comes from,
/// and the field that chooses another (D217), or the list of cameras (D528),
/// Spout senders or NDI sources (D575) to choose from. A scene whose shaders
/// never read `syn_Media` gets no row unless media was chosen anyway.
fn media_row(
    ui: &mut Ui,
    theme: &Palette,
    media: MediaPanel<'_>,
    (draft, live): (&mut Option<String>, &mut Option<crate::live::Listing>),
    actions: &mut Vec<Action>,
) {
    if !media.read && !media.chosen && draft.is_none() && live.is_none() {
        return;
    }
    if let Some(listing) = live.as_mut() {
        if live_row(ui, theme, listing, actions) {
            *live = None;
        }
        return;
    }
    let Some(text) = draft.as_mut() else {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("Media")
                    .small()
                    .color(theme::rgb(theme.text_muted)),
            );
            let (what, hover) = media_words(media);
            let mut label =
                egui::RichText::new(what)
                    .small()
                    .color(theme::rgb(if media.showing.is_some() {
                        theme.text
                    } else {
                        theme.text_faint
                    }));
            if media.loading {
                label = label.italics();
            }
            ui.label(label).on_hover_text(hover);
            if !media.read {
                ui.label(
                    egui::RichText::new("(this scene does not read it)")
                        .small()
                        .color(theme::rgb(theme.text_faint)),
                );
            }
            if widgets::button(ui, theme, None, "Choose")
                .on_hover_text("Show a picture, or a folder of pictures, behind syn_Media")
                .clicked()
            {
                *draft = Some(
                    media
                        .showing
                        .filter(|_| media.from == MediaFrom::Chosen)
                        .filter(|path| strobe_scene::live::source_of(path).is_none())
                        .map(|path| path.display().to_string())
                        .unwrap_or_default(),
                );
            }
            for (kind, label, hover) in LIVE_BUTTONS {
                if widgets::button(ui, theme, None, label)
                    .on_hover_text(hover)
                    .clicked()
                {
                    *live = Some(crate::live::Listing::start(kind));
                }
            }
            if media.chosen
                && widgets::button(ui, theme, None, "Scene's own")
                    .on_hover_text("Give each scene its own media back")
                    .clicked()
            {
                actions.push(Action::SetMedia(None));
            }
        });
        return;
    };
    let mut done = false;
    ui.horizontal(|ui| {
        let field = form::field(
            ui,
            theme,
            "Media path",
            text,
            "A picture, or a folder of pictures",
            (ui.available_width() - 120.0).max(80.0),
        );
        let entered = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        let path = crate::trusted::clean_path(text);
        if (widgets::button(ui, theme, None, "Use").clicked() || entered) && !path.is_empty() {
            actions.push(Action::SetMedia(Some(std::path::PathBuf::from(path))));
            done = true;
        }
        if widgets::button(ui, theme, None, "Cancel").clicked() {
            done = true;
        }
    });
    if done {
        *draft = None;
    }
}

/// The Media row's live-source buttons: the kind each lists, its label and
/// its hover line (D528, D575).
const LIVE_BUTTONS: [(Kind, &str, &str); 3] = [
    (Kind::Camera, "Camera", "Show a webcam behind syn_Media"),
    (
        Kind::Spout,
        "Spout",
        "Show another app's Spout output (Resolume, TouchDesigner, OBS) behind syn_Media",
    ),
    (
        Kind::Ndi,
        "NDI",
        "Show an NDI source on the network behind syn_Media",
    ),
];

/// What the live-source row says for `kind`: its label, while listing, and
/// when nothing is there.
fn live_words(kind: Kind) -> (&'static str, &'static str, &'static str) {
    match kind {
        Kind::Camera => ("Camera", "Looking for cameras", "No camera found"),
        Kind::Spout => (
            "Spout",
            "Looking for Spout senders",
            "No Spout sender is running",
        ),
        Kind::Ndi => (
            "NDI",
            "Looking for NDI sources",
            "No NDI source found on the network",
        ),
    }
}

/// The hover line on one source's button.
fn live_hover(kind: Kind) -> &'static str {
    match kind {
        Kind::Camera => {
            "Show this camera behind syn_Media in every scene; it comes back by itself if it is unplugged and plugged in again"
        }
        Kind::Spout => {
            "Show this sender behind syn_Media in every scene; it comes back by itself if the sending app stops and starts again"
        }
        Kind::Ndi => {
            "Show this source behind syn_Media in every scene; it comes back by itself if it stops and starts sending again"
        }
    }
}

/// The sources of one kind to choose from, one button each, while the list
/// is open. True when it is done (a source chosen, or cancelled).
fn live_row(
    ui: &mut Ui,
    theme: &Palette,
    listing: &mut crate::live::Listing,
    actions: &mut Vec<Action>,
) -> bool {
    let kind = listing.kind();
    let (label, asking, none) = live_words(kind);
    let mut done = false;
    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new(label)
                .small()
                .color(theme::rgb(theme.text_muted)),
        );
        let faint = |text: &str| {
            egui::RichText::new(text)
                .small()
                .color(theme::rgb(theme.text_faint))
        };
        match listing.poll() {
            crate::live::Listed::Asking => {
                ui.label(faint(asking).italics());
                // The answer comes from another thread: look again soon.
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100));
            }
            crate::live::Listed::Found(names) if names.is_empty() => {
                ui.label(faint(none));
            }
            crate::live::Listed::Found(names) => {
                for name in names {
                    if widgets::button(ui, theme, None, name.as_str())
                        .on_hover_text(live_hover(kind))
                        .clicked()
                    {
                        actions.push(Action::SetMedia(Some(strobe_scene::live::path_for(
                            kind, name,
                        ))));
                        done = true;
                    }
                }
            }
            crate::live::Listed::Failed(why) => {
                ui.label(faint(&format!("Listing failed: {why}")));
            }
        }
        if widgets::button(ui, theme, None, "Cancel").clicked() {
            done = true;
        }
    });
    done
}

/// Says the playing scene changes its look on a new song (D489), with the
/// button that changes it now, for a mix the song detector cannot hear.
fn transitions_row(ui: &mut Ui, theme: &Palette, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new("Song")
                .small()
                .color(theme::rgb(theme.text_muted)),
        );
        ui.label(
            egui::RichText::new("A new song gives it a new look")
                .small()
                .color(theme::rgb(theme.text)),
        )
        .on_hover_text(
            "The scene's transitions: some numbers jump to another of their values and some colours crossfade when Strobe hears the next track start",
        );
        if widgets::button(ui, theme, None, "New song")
            .on_hover_text(
                "Change the look now, as a new song would. A playlist cue that waits for a new song ends too.",
            )
            .clicked()
        {
            actions.push(Action::NewSong);
        }
    });
}

/// The media row's words: what shows, and a hover line saying where it
/// comes from.
fn media_words(media: MediaPanel<'_>) -> (String, String) {
    let Some(path) = media.showing else {
        return (
            "None".to_string(),
            "Nothing shows behind syn_Media".to_string(),
        );
    };
    let live = strobe_scene::live::source_of(path);
    let name = match live {
        Some(source) => format!("{} {}", source.kind, source.name),
        None => path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        ),
    };
    let from = match media.from {
        MediaFrom::Scene => "the scene's own",
        MediaFrom::Cue => "named by this cue",
        MediaFrom::Chosen => "chosen",
    };
    let state = match (media.loading, live) {
        (true, Some(_)) => ", opening",
        (true, None) => ", loading",
        (false, _) => "",
    };
    (
        format!("{name} ({from}{state})"),
        path.display().to_string(),
    )
}

/// The names of the scene controls and meta controls that a pinned macro
/// drives as a whole (not one component).
/// The marks of the mappings that drive each control of `bank` (D563):
/// the source's short name for the row, and in full, with its kind and
/// device, for the tooltip. Empty with no bank. Kept between frames until
/// a mapping, a macro or the bank changes (D800).
fn mapping_marks(
    engine: &strobe_io::Engine,
    which: BankId,
    bank: Option<&ControlBank>,
) -> std::rc::Rc<[Vec<controls::Mark>]> {
    super::cache::mapping_marks(engine, which, bank, |bank| make_marks(engine, which, bank))
}

/// [`mapping_marks`], worked out.
fn make_marks(
    engine: &strobe_io::Engine,
    which: BankId,
    bank: &ControlBank,
) -> Vec<Vec<controls::Mark>> {
    engine
        .sources_by_control(which, bank)
        .iter()
        .map(|sources| {
            sources
                .iter()
                .map(|source| controls::Mark {
                    tag: source.tag(),
                    full: match source.device() {
                        Some(device) => {
                            format!("{} {} from {device}", source.badge(), source.label())
                        }
                        None => format!("{} {}", source.badge(), source.label()),
                    },
                })
                .collect()
        })
        .collect()
}

fn pinned_names(macros: &strobe_io::MacroSet) -> (Vec<String>, Vec<String>) {
    let mut scene = Vec::new();
    let mut meta = Vec::new();
    for found in macros.pinned() {
        match &found.target {
            strobe_io::Target::Control {
                name,
                component: None,
            } => scene.push(name.clone()),
            strobe_io::Target::Meta {
                name,
                component: None,
            } => meta.push(name.clone()),
            strobe_io::Target::Control { .. }
            | strobe_io::Target::Meta { .. }
            | strobe_io::Target::Command { .. }
            | strobe_io::Target::Cue { .. }
            | strobe_io::Target::FavSlot { .. }
            | strobe_io::Target::Preset { .. }
            | strobe_io::Target::Deck
            | strobe_io::Target::DeckMode
            | strobe_io::Target::Window { .. }
            | strobe_io::Target::Macro { .. }
            | strobe_io::Target::Action(_) => {}
        }
    }
    (scene, meta)
}

/// "Generate controls": the button, the worker's progress, or its result
/// for review (D202). The worker runs in its own process, so the show keeps
/// playing; the result is a new scene, and the source is never changed.
fn generate_strip(
    ui: &mut Ui,
    theme: &Palette,
    panel: GeneratePanel<'_>,
    reviews: &mut Vec<Review>,
    actions: &mut Vec<Action>,
) {
    let read_only = panel.read_only;
    if let Some((scene, seconds)) = panel.running {
        widgets::banner(
            ui,
            theme,
            Tone::Info,
            &format!("Measuring {scene} for controls ({seconds:.0} s). The show keeps playing."),
            |ui| {
                if widgets::button(ui, theme, None, "Cancel").clicked() {
                    actions.push(Action::CancelGenerate);
                }
            },
        );
        ui.add_space(SPACE_XS);
        return;
    }
    match panel.outcome {
        Some(Outcome::Done(summary)) => review(ui, theme, summary, reviews, actions, read_only),
        Some(Outcome::Failed { message }) => {
            widgets::banner(
                ui,
                theme,
                Tone::Error,
                &format!("No controls generated: {message}"),
                |ui| {
                    if widgets::button(ui, theme, None, "Dismiss").clicked() {
                        actions.push(Action::DismissGenerated);
                    }
                },
            );
            ui.add_space(SPACE_XS);
        }
        None => {
            let tip = "Measure the scene's literal numbers in the background, while the show \
                       plays, and propose the strongest as controls. Nothing is saved until \
                       you choose in the review.";
            let start = if panel.authored {
                widgets::button(ui, theme, Some(Icon::Controls), "Add generated controls")
            } else {
                widgets::primary_button(ui, theme, "Generate controls")
            };
            if start.on_hover_text(tip).clicked() {
                actions.push(Action::GenerateControls);
            }
            ui.add_space(SPACE_XS);
        }
    }
}

/// A suggested reaction, with the button that accepts it (D1348). Nothing
/// moves until the scene plays with the new controls.
fn idea(
    ui: &mut Ui,
    theme: &Palette,
    suggestion: &crate::generate::AudioSuggestion,
    heard: &str,
    edit: &mut Review,
) {
    ui.horizontal_wrapped(|ui| {
        let (words, label) = if edit.react {
            (
                format!("{} will follow {heard} once the scene plays.", edit.name),
                "Don't react",
            )
        } else {
            (
                format!("{} could follow {heard}. {}", edit.name, suggestion.reason),
                "Make it react",
            )
        };
        whole(
            ui,
            egui::RichText::new(words)
                .small()
                .color(theme::rgb(theme.text_muted)),
        );
        let button = widgets::button(ui, theme, None, label);
        if super::help::hovered(
            button,
            "Its reaction is set when the scene plays, and changed or removed on its row",
        )
        .clicked()
        {
            edit.react = !edit.react;
        }
    });
}

/// The worker's result: what it made, how faithful it is, each control to
/// keep or drop and re-range (D219), and the ways on: save into the scene
/// (D488), keep it as a copy, or discard it. `read_only` (one of
/// Synesthesia's scenes) leaves only the copy.
fn review(
    ui: &mut Ui,
    theme: &Palette,
    summary: &Summary,
    reviews: &mut Vec<Review>,
    actions: &mut Vec<Action>,
    read_only: bool,
) {
    if reviews.len() != summary.kept.len() {
        *reviews = summary.kept.iter().map(Review::of).collect();
    }
    theme::card(theme).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let Some(written) = summary.written.as_ref() else {
            // Nothing could be measured is not the same finding as nothing
            // that mattered (D995): say which, and offer only Dismiss.
            let text = match summary.not_measured.as_deref() {
                Some(why) => format!("Not measured: {why}"),
                None => format!(
                    "No useful controls in {}: {} literal(s) measured, none moved the picture enough.",
                    summary.scene, summary.candidates
                ),
            };
            ui.label(egui::RichText::new(text).color(theme::rgb(theme.text)));
            if widgets::button(ui, theme, None, "Dismiss").clicked() {
                actions.push(Action::DismissGenerated);
            }
            return;
        };
        let name = written
            .file_name()
            .map(|n| n.to_string_lossy().trim_end_matches(".synScene").to_owned())
            .unwrap_or_default();
        let keeping = reviews.iter().filter(|r| r.keep).count();
        ui.label(
            egui::RichText::new(format!(
                "{keeping} of {} control(s) kept for {}",
                summary.kept.len(),
                summary.scene
            ))
            .strong()
            .color(theme::rgb(theme.text)),
        );
        if let Some(why) = summary.not_measured.as_deref() {
            ui.label(
                egui::RichText::new(format!("Some literals were not measured: {why}"))
                    .small()
                    .color(theme::rgb(theme.text_muted)),
            );
        }
        let faithful = summary
            .fidelity
            .map_or_else(|| "not measured".to_owned(), |f| format!("{:.1}% off", f * 100.0));
        ui.label(
            egui::RichText::new(format!(
                "At their defaults the picture is the original's ({faithful}). Nothing is saved \
                 into the scene until you choose; they are in a copy, {name}, until then."
            ))
            .small()
            .color(theme::rgb(theme.text_muted)),
        );
        ui.add_space(SPACE_XS);
        let strongest = summary
            .kept
            .iter()
            .filter_map(|k| k.score)
            .fold(f32::EPSILON, f32::max);
        for (kept, edit) in summary.kept.iter().zip(reviews.iter_mut()) {
            // Wrapped: a row is wider than a pane at its narrowest, and an
            // unwrapped one pushed the dock under the toolbar (U-09).
            ui.horizontal_wrapped(|ui| {
                let keep = ui
                    .add(egui_material3::MaterialCheckbox::new(&mut edit.keep, ""))
                    .on_hover_text("Keep this control; untick to leave the number as it was");
                widgets::name_control(ui, keep.id, format_args!("Keep {}", kept.name));
                // The bar in a fixed column, so a long colour range never
                // runs under it.
                let fraction = kept.score.unwrap_or(0.0) / strongest;
                // The bar is display only; its hover text is all the response
                // is for.
                let _ = widgets::meter(ui, theme, fraction, theme.accent, 36.0)
                    .on_hover_text("How much the picture moves with it, against the strongest");
                if edit.keep {
                    // Renamable while kept (D246); checked when applied.
                    form::field(ui, theme, "Control name", &mut edit.name, "", 130.0)
                    .on_hover_text(format!(
                        "The control's name in the copy (proposed: {}). Letters, digits and _.",
                        kept.name
                    ));
                } else {
                    whole(
                        ui,
                        egui::RichText::new(&kept.name)
                            .monospace()
                            .color(theme::rgb(theme.text_faint)),
                    );
                }
                let slider = kept.default.len() == 1 && kept.min.len() == 1;
                if slider && edit.keep {
                    whole(
                        ui,
                        egui::RichText::new(format!("{} · {:.2}", kept.group, kept.default[0]))
                            .small()
                            .color(theme::rgb(theme.text_muted)),
                    )
                    .on_hover_text(&kept.context);
                    range_fields(ui, kept, edit);
                } else {
                    whole(
                        ui,
                        egui::RichText::new(format!("{} · {}", kept.group, range(kept)))
                            .small()
                            .color(theme::rgb(theme.text_muted)),
                    )
                    .on_hover_text(&kept.context);
                }
            });
        }
        for suggestion in &summary.suggestions {
            let at = summary
                .kept
                .iter()
                .position(|kept| kept.name == suggestion.control);
            let edit = at.and_then(|at| reviews.get_mut(at)).filter(|r| r.keep);
            if let (Some(edit), Some((_, heard))) = (edit, crate::generate::heard(suggestion)) {
                idea(ui, theme, suggestion, heard, edit);
            }
        }
        ui.add_space(SPACE_XS);
        let edited = summary
            .kept
            .iter()
            .zip(reviews.iter())
            .any(|(kept, edit)| edit.changes(kept));
        ui.horizontal_wrapped(|ui| {
            if !read_only
                && widgets::primary_button(ui, theme, "Save to this scene")
                    .on_hover_text(format!(
                        "Write the kept controls into {} itself, backing up what they replace \
                         (the Editor's Restore backup undoes it), and reload it",
                        summary.scene
                    ))
                    .clicked()
            {
                actions.push(Action::SaveGeneratedToScene);
            }
            let copy = if edited {
                format!("Keep as {name}")
            } else {
                format!("Open {name}")
            };
            let tip = if edited {
                "Write the copy again with the controls kept and their ranges, then open it; \
                 the original scene is not touched"
            } else {
                "Open the copy; the original scene is not touched"
            };
            let open = if read_only {
                widgets::primary_button(ui, theme, &copy)
            } else {
                widgets::button(ui, theme, None, &copy)
            };
            if open.on_hover_text(tip).clicked() {
                actions.push(Action::OpenGenerated);
            }
            if widgets::button(ui, theme, None, "Discard")
                .on_hover_text("Delete the copy. The original scene is not touched.")
                .clicked()
            {
                actions.push(Action::DiscardGenerated);
            }
        });
        if read_only {
            ui.label(
                egui::RichText::new(
                    "This is one of Synesthesia's scenes, which Strobe never changes: keep the \
                     controls as a copy in your library.",
                )
                .small()
                .color(theme::rgb(theme.text_muted)),
            );
        }
    });
    ui.add_space(SPACE_XS);
}

/// A label that moves to the next line whole in a wrapped row, rather
/// than breaking across two.
fn whole(ui: &mut Ui, text: egui::RichText) -> egui::Response {
    ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend))
}

/// A kept slider's range, edited in place. The bounds stay either side of
/// the default, so the control can still reach the original value.
fn range_fields(ui: &mut Ui, kept: &Kept, edit: &mut Review) {
    let default = kept.default.first().copied().unwrap_or(0.0);
    let span = (edit.max - edit.min).abs().max(0.01);
    let speed = span / 200.0;
    let field = ui
        .add(
            egui_material3::MaterialNumberField::outlined(&mut edit.min)
                .id_salt("range_min")
                .step(f64::from(speed))
                .range(f32::MIN..=default)
                .decimals(3)
                .width(84.0),
        )
        .on_hover_text("The lowest the control goes");
    widgets::name_control(ui, field.id, "Range from");
    ui.label("–");
    let field = ui
        .add(
            egui_material3::MaterialNumberField::outlined(&mut edit.max)
                .id_salt("range_max")
                .step(f64::from(speed))
                .range(default..=f32::MAX)
                .decimals(3)
                .width(84.0),
        )
        .on_hover_text("The highest the control goes");
    widgets::name_control(ui, field.id, "Range to");
}

/// `0.5 (0–2)` for a slider, `(0.8, 0.3, 0.1)` for a colour.
fn range(kept: &Kept) -> String {
    let join = |values: &[f32]| {
        values
            .iter()
            .map(|v| format!("{v:.2}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match (
        kept.default.as_slice(),
        kept.min.as_slice(),
        kept.max.as_slice(),
    ) {
        ([value], [min], [max]) => format!("{value:.2} ({min:.2}–{max:.2})"),
        (values, _, _) => format!("({})", join(values)),
    }
}

/// One line (or a short paragraph) on how the scene's script is doing: a
/// dead script must be visible without opening the console.
fn script_status(ui: &mut Ui, theme: &Palette, state: &ScriptState, actions: &mut Vec<Action>) {
    match state {
        ScriptState::Running => {
            ui.horizontal(|ui| {
                icons::show(
                    ui,
                    Icon::Check,
                    icons::DISCLOSURE,
                    theme::rgb(theme.success),
                );
                ui.label(
                    egui::RichText::new("script.js running")
                        .small()
                        .color(theme::rgb(theme.text_muted)),
                );
            });
        }
        ScriptState::Faulted {
            consecutive,
            message,
        } => widgets::banner(
            ui,
            theme,
            Tone::Warning,
            &format!("script.js fault ({consecutive} in a row): {message}"),
            |ui| restart_button(ui, theme, actions),
        ),
        ScriptState::Disabled { message } => widgets::banner(
            ui,
            theme,
            Tone::Error,
            &format!("script.js disabled: {message}"),
            |ui| restart_button(ui, theme, actions),
        ),
        ScriptState::Paused { message } => widgets::banner(
            ui,
            theme,
            Tone::Warning,
            &format!("script.js paused, it runs again shortly: {message}"),
            |ui| restart_button(ui, theme, actions),
        ),
    }
}

/// The banner's "Restart script" button: evaluates `script.js` again, with
/// the scene's controls and picture left as they are (D911).
fn restart_button(ui: &mut Ui, theme: &Palette, actions: &mut Vec<Action>) {
    if widgets::button(ui, theme, None, "Restart script")
        .on_hover_text("Run script.js again from its start. The scene stays as it is.")
        .clicked()
    {
        actions.push(Action::RestartScript);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one call site; the bank, its meta bank, the state and the pins are each needed"
)]
fn groups(
    ui: &mut Ui,
    theme: &Palette,
    bank: &mut ControlBank,
    meta: Option<&mut ControlBank>,
    state: &mut super::state::UiState,
    pins: &mut controls::Extras<'_>,
    meta_pins: &mut controls::Extras<'_>,
    (scale, scene): (controls::Scale, &str),
) {
    // The layouts are taken out of the state for the frame, so the rows can
    // still write collapse state; a move, not a copy (D820).
    let mut layouts = std::mem::take(&mut state.control_layouts);
    let (scene_layout, meta_layout) = layouts.pair(scale);
    scene_layout.refresh(scene, bank.defs());
    // The pane's one scroll area is around everything below its header.
    ui.scope(|ui| {
        // A scene with many controls can be narrowed by name (U-21).
        if bank.defs().len() >= FILTER_FROM {
            let width = ui.available_width();
            let field = form::field(
                ui,
                theme,
                "Filter controls",
                &mut state.control_filter,
                "Filter controls",
                width,
            );
            if std::mem::take(&mut state.focus_control_filter) {
                field.request_focus();
            }
            ui.add_space(SPACE_XS);
        }
        sweep_row(ui, theme, bank, state, scene);
        sections(ui, "scene-groups", scale, scene_layout, |ui, section| {
            scene_section(ui, theme, bank, state, pins, (section, scene), scale);
        });
        if let Some(Ask::Stop(_)) = pins.react {
            // A reaction set with care is one Undo away from a slip.
            state.control_undo.push(scene, bank);
        }
        reactions::answer(pins.react.take(), bank, &mut state.reacting);
        // Bangs are left alone by default and random; say so once, near
        // the end, only if the scene has any.
        let has_bang = bank
            .defs()
            .iter()
            .any(|def| matches!(def.kind, ControlKind::Bang(_)));
        if has_bang {
            ui.label(
                egui::RichText::new("Default and random leave bangs alone.")
                    .small()
                    .color(theme::rgb(theme.text_faint)),
            );
        }
        if let Some(meta) = meta {
            meta_section(ui, theme, meta, state, meta_layout, meta_pins, scale);
        }
    });
    state.control_layouts = layouts;
}

/// What the Controls row's menu chose.
enum Sweep {
    Reset,
    Random,
    Still,
    Undo,
}

/// The row above the groups (U-20, D931): how many controls are off their
/// defaults, then Reset all, Randomise all, Stop all reactions and Undo for
/// the last of those.
fn sweep_row(
    ui: &mut Ui,
    theme: &Palette,
    bank: &mut ControlBank,
    state: &mut super::state::UiState,
    scene: &str,
) {
    let changed = control_undo::modified(bank);
    // The words are rebuilt only when the count moves; a frame that did not
    // change them allocates nothing for them (D800, D931).
    let reacting = bank.reactions().count();
    if state.control_changed.0 != Some((changed, reacting)) {
        state.control_changed = (
            Some((changed, reacting)),
            match (changed, reacting) {
                (0, 0) => "Unchanged".to_string(),
                (_, 0) => format!("{changed} changed"),
                (0, _) => format!("{reacting} reacting"),
                (_, _) => format!("{changed} changed, {reacting} reacting"),
            },
        );
    }
    let colour = if changed + reacting == 0 {
        theme.text_faint
    } else {
        theme.accent
    };
    let can = state.control_undo.can_undo(scene);
    let mut choice = None;
    let narrowable = bank.defs().len() >= FILTER_FROM;
    ui.horizontal_wrapped(|ui| {
        // One button; its menu is built only while it is open, so the row
        // costs a label and a button a frame.
        let more = widgets::button(ui, theme, None, "All controls")
            .on_hover_text("Reset all, Randomise all, Stop all reactions, or Undo");
        widgets::button_menu(&more, |ui| {
            if widgets::menu_item(ui, None, "Reset all", true).clicked() {
                choice = Some(Sweep::Reset);
                ui.close();
            }
            if widgets::menu_item(ui, None, "Randomise all", true).clicked() {
                choice = Some(Sweep::Random);
                ui.close();
            }
            if widgets::menu_item(ui, None, "Stop all reactions", bank.reacts()).clicked() {
                choice = Some(Sweep::Still);
                ui.close();
            }
            if widgets::menu_item(ui, None, "Undo", can).clicked() {
                choice = Some(Sweep::Undo);
                ui.close();
            }
        });
        // After the button, whose height sets the row's, so the words sit
        // level with it.
        ui.label(
            egui::RichText::new(state.control_changed.1.as_str())
                .small()
                .color(theme::rgb(colour)),
        );
        if narrowable
            && widgets::tool_button(
                ui,
                theme,
                Icon::Controls,
                "Changed",
                state.control_changed_only,
                "Show only the controls that are off their default",
            )
            .clicked()
        {
            state.control_changed_only = !state.control_changed_only;
        }
    });
    if narrowable && state.control_changed_only && changed == 0 {
        ui.label(
            egui::RichText::new("No control is off its default.")
                .small()
                .color(theme::rgb(theme.text_faint)),
        );
    }
    match choice {
        Some(Sweep::Reset) => {
            state.control_undo.push(scene, bank);
            for index in 0..bank.defs().len() {
                bank.set_default(index);
            }
        }
        Some(Sweep::Random) => {
            state.control_undo.push(scene, bank);
            for index in 0..bank.defs().len() {
                bank.randomize(index, || state.random_unit());
            }
        }
        Some(Sweep::Still) => {
            state.control_undo.push(scene, bank);
            bank.clear_reactions();
        }
        Some(Sweep::Undo) => {
            state.control_undo.undo(scene, bank);
        }
        None => {}
    }
    ui.add_space(SPACE_XS);
}

/// The most height the "no controls" block takes (U-28).
const EMPTY_BLOCK_HEIGHT: f32 = 220.0;

/// A scene with at least this many controls gets a filter field (U-21).
pub const FILTER_FROM: usize = 8;

/// One section of the scene's controls (D820): a card with its header and,
/// unless collapsed, its rows. Collapse is remembered per scene.
fn scene_section(
    ui: &mut Ui,
    theme: &Palette,
    bank: &mut ControlBank,
    state: &mut super::state::UiState,
    pins: &mut controls::Extras<'_>,
    (section, scene): (&Section, &str),
    scale: controls::Scale,
) {
    let narrowed;
    let narrowing = bank.defs().len() >= FILTER_FROM
        && (!state.control_filter.trim().is_empty() || state.control_changed_only);
    let section = if narrowing {
        let off_default = |index: usize| control_undo::is_changed(bank, index);
        let changed: Option<&dyn Fn(usize) -> bool> =
            state.control_changed_only.then_some(&off_default);
        match control_layout::filtered(section, bank.defs(), &state.control_filter, changed) {
            Some(found) => {
                narrowed = found;
                &narrowed
            }
            None => return,
        }
    } else {
        section
    };
    card(ui, theme, |ui| {
        if asked_for(state, pins)
            && let Some(open) = pins.editing
            && section.indices().any(|index| index == open)
        {
            state.set_collapsed(&section.collapse_key, false);
        }
        let collapsed = state.is_collapsed(&section.collapse_key);
        match group_header(
            ui,
            theme,
            (&section.title, &section.collapse_key),
            collapsed,
            section.items.len(),
        ) {
            HeaderAction::None => {}
            HeaderAction::Toggle => state.set_collapsed(&section.collapse_key, !collapsed),
            HeaderAction::Default => {
                state.control_undo.push(scene, bank);
                for index in section.indices() {
                    bank.set_default(index);
                }
            }
            HeaderAction::Random => {
                state.control_undo.push(scene, bank);
                for index in section.indices() {
                    bank.randomize(index, || state.random_unit());
                }
            }
        }
        if !collapsed {
            ui.add_space(SPACE_XS);
            packed(
                ui,
                theme,
                bank,
                (&mut *pins, &mut state.reacting),
                &section.items,
                scale,
            );
        }
    });
}

/// Whether the editor `pins` have open was just asked for and is not drawn
/// yet: asked for on a macro card, its row may be in a folded group (D1225).
fn asked_for(state: &super::state::UiState, pins: &controls::Extras<'_>) -> bool {
    pins.editing.is_some() && state.reacting.is_some_and(|editing| editing.is_fresh())
}

/// A section's card (D820): a filled surface a step above the panel
/// (the M3 surface container), under the rows' raised surface, with a
/// small inset; the gap to the next section under it.
fn card(ui: &mut Ui, theme: &Palette, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(theme::rgb(theme.panel.lerp(theme.raised, 0.5)))
        .corner_radius(egui::CornerRadius::same(theme::radius_lg()))
        .inner_margin(theme::margin_xy(CARD_PAD, CARD_PAD))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    // SECTION_GAP, as the placement estimates it.
    ui.add_space(SPACE_SM);
}

/// A section's rows (D820): a slider, list or pad on a row of its own, and
/// each run of toggles, bangs and colours packed into a grid of equal
/// cells, as many to a line as fit.
fn packed(
    ui: &mut Ui,
    theme: &Palette,
    bank: &mut ControlBank,
    (pins, editing): (&mut controls::Extras<'_>, &mut Option<Editing>),
    items: &[Item],
    scale: controls::Scale,
) {
    let width = ui.available_width();
    // The open reaction's editor, under the row or the line of cells its
    // control is in (D1224).
    let open = pins.editing;
    let mut under =
        |ui: &mut Ui, bank: &mut ControlBank, pins: &mut controls::Extras<'_>, line: &[Item]| {
            if let Some(index) = open
                && line.iter().any(|item| item.index == index)
                && let Some(ask) = reactions::editor(ui, theme, bank, index, editing, scale)
            {
                pins.react = Some(ask);
            }
        };
    for (start, end) in control_layout::runs(items) {
        let Some(run) = items.get(start..end) else {
            continue;
        };
        let cells = run.first().is_some_and(|item| item.shape == Shape::Cell);
        if !cells {
            for item in run {
                let one = std::slice::from_ref(&item.index);
                controls::rows(ui, theme, bank, one, Some(&mut *pins), scale);
                under(ui, bank, pins, std::slice::from_ref(item));
            }
            continue;
        }
        let per = control_layout::cells_per_line(scale, width, run.len());
        let cell = ((width - SPACE_XS * (per as f32 - 1.0)) / per as f32).max(0.0);
        let height = scale.bar_height(theme::density());
        for line in run.chunks(per) {
            // Top-aligned: a centred line put each cell after the first
            // lower, by half of the line's growing height.
            ui.horizontal_top(|ui| {
                super::cache::spacing_x(ui, SPACE_XS);
                for item in line {
                    ui.allocate_ui_with_layout(
                        Vec2::new(cell, height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(cell);
                            let one = std::slice::from_ref(&item.index);
                            controls::rows(ui, theme, bank, one, Some(&mut *pins), scale);
                        },
                    );
                }
            });
            under(ui, bank, pins, line);
        }
    }
}

/// Lays a layout's sections out in columns (D820): as many as
/// [`control_layout::columns_for`] fits, each section in the column the
/// cached placement chose, top to bottom in reading order. Focus walks a
/// column before the next.
fn sections(
    ui: &mut Ui,
    salt: &str,
    scale: controls::Scale,
    layout: &mut Layout,
    mut draw: impl FnMut(&mut Ui, &Section),
) {
    let width = ui.available_width();
    let columns = control_layout::columns_for(scale, width);
    let column_width = control_layout::column_width(width, columns);
    layout.place(columns, column_width, scale, theme::density());
    let layout = &*layout;
    ui.push_id(salt, |ui| {
        let origin = ui.cursor().min;
        let mut bottom = origin.y;
        for column in 0..columns {
            let x = origin.x + column as f32 * (column_width + control_layout::GUTTER);
            let rect = egui::Rect::from_min_max(
                egui::pos2(x, origin.y),
                egui::pos2(x + column_width, f32::INFINITY),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(column)
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            for (section, at) in layout.sections().iter().zip(layout.columns()) {
                if usize::from(*at) == column {
                    draw(&mut child, section);
                }
            }
            bottom = bottom.max(child.min_rect().bottom());
        }
        ui.advance_cursor_after_rect(egui::Rect::from_min_max(
            origin,
            egui::pos2(origin.x + width, bottom),
        ));
    });
}

/// The height of a group header, and of an output group's title.
const HEADER_HEIGHT: f32 = 26.0;

/// A group's name in the header's capitals, at `x` on `rect`'s middle;
/// returns where the name ends.
fn header_name(ui: &Ui, rect: egui::Rect, x: f32, name: &str, color: egui::Color32) -> f32 {
    let galley =
        ui.painter()
            .layout_no_wrap(name.to_uppercase(), super::fonts::strong(11.0), color);
    let size = galley.size();
    let end = x + size.x;
    ui.painter()
        .galley(egui::pos2(x, rect.center().y - size.y / 2.0), galley, color);
    end
}

/// The hairline under a group header: what marks a group off now that it
/// has no card (D512).
fn header_rule(ui: &Ui, theme: &Palette, rect: egui::Rect) {
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        egui::Stroke::new(1.0, theme::rgb(theme.border)),
    );
}

/// A group header's Default or Random button: a 20-point square, so it
/// sits inside the 26-point header rather than over its rule and the rows
/// around it, with no fill until the pointer is on it, since the header has
/// none either.
fn header_action(ui: &mut Ui, theme: &Palette, icon: Icon, tooltip: &str) -> egui::Response {
    const SIDE: f32 = 20.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(SIDE), Sense::click());
    let lift = widgets::hover_t(ui, response.id, response.hovered());
    if lift > 0.0 {
        ui.painter().rect_filled(
            rect,
            egui::CornerRadius::same(theme::radius()),
            theme::rgb(theme.hover).gamma_multiply(lift),
        );
    }
    icons::paint(
        ui.painter(),
        egui::Rect::from_center_size(rect.center(), Vec2::splat(icons::DISCLOSURE + 1.0)),
        icon,
        theme::rgb(theme.text),
    );
    // The tooltip's first words name it: "Random", "Default".
    let name = tooltip.split(':').next().unwrap_or(tooltip);
    widgets::accessible(
        ui,
        &response,
        egui::Role::Button,
        name,
        None,
        egui::CornerRadius::same(theme::radius()),
    );
    super::help::hovered(response, tooltip)
}

/// An output group's title, which has nothing to click: the group header's
/// capitals and rule, without the chevron and the actions.
fn group_title(ui: &mut Ui, theme: &Palette, name: &str) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, HEADER_HEIGHT), Sense::hover());
    header_name(
        ui,
        rect,
        rect.left() + 2.0,
        name,
        theme::rgb(theme.text_muted),
    );
    header_rule(ui, theme, rect);
    ui.add_space(SPACE_XS);
}

/// The output-wide meta controls (master, colour, mirror, audio gains),
/// drawn under the scene's own. They belong to the output, not the scene:
/// they are applied after the last pass (D180), and a script reaches them
/// with a `meta/` prefix. Collapsed by the operator, saved with the layout.
fn meta_section(
    ui: &mut Ui,
    theme: &Palette,
    meta: &mut ControlBank,
    state: &mut super::state::UiState,
    layout: &mut Layout,
    pins: &mut controls::Extras<'_>,
    scale: controls::Scale,
) {
    // The collapse key keeps its old name, so a layout saved before the
    // section was renamed keeps it folded or open.
    const NAME: &str = "Output (meta)";
    if asked_for(state, pins) {
        state.set_collapsed(NAME, false);
    }
    let collapsed = state.is_collapsed(NAME);
    ui.add_space(SPACE_SM);
    ui.horizontal(|ui| {
        // The chevron points the way the group headers' do: right while
        // closed, down while open.
        let chevron = if collapsed {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        };
        if widgets::button(ui, theme, Some(chevron), "Output controls")
            .on_hover_text(
                "Master level, colour, mirror and audio for the whole output, applied after the \
                 scene. They stay as they are when the scene changes.",
            )
            .clicked()
        {
            state.set_collapsed(NAME, !collapsed);
        }
        // Reset output at the far end, a hairline between: the section's
        // heading spans the columns its groups flow into (D512).
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::button(ui, theme, Some(Icon::Reset), "Reset output")
                .on_hover_text("Return every output control to neutral")
                .clicked()
            {
                for index in 0..meta.defs().len() {
                    meta.set_default(index);
                }
                if let Some(panel) = pins.palettes.as_mut() {
                    panel.asked = Some(Action::Palette(Act::Choose(None)));
                }
            }
            let gap = ui.available_rect_before_wrap();
            if gap.width() > SPACE_MD * 2.0 {
                ui.painter().hline(
                    gap.left() + SPACE_XS..=gap.right() - SPACE_SM,
                    gap.center().y,
                    egui::Stroke::new(1.0, theme::rgb(theme.border)),
                );
            }
        });
    });
    if collapsed {
        return;
    }
    ui.add_space(SPACE_SM);
    // The output's groups are cards in the same columns, titled but with no
    // chevron or actions: Reset output above is their one action.
    layout.refresh("output", meta.defs());
    sections(ui, "output-groups", scale, layout, |ui, section| {
        card(ui, theme, |ui| {
            group_title(ui, theme, &super::cache::display_name(&section.title));
            if section.title == PALETTE_GROUP
                && let Some(panel) = pins.palettes.as_mut()
            {
                super::palettes::show(ui, theme, panel, scale);
            }
            packed(
                ui,
                theme,
                meta,
                (&mut *pins, &mut state.reacting),
                &section.items,
                scale,
            );
        });
    });
    reactions::answer(pins.react.take(), meta, &mut state.reacting);
}

/// What a group header's click did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeaderAction {
    None,
    Toggle,
    Default,
    Random,
}

/// A group header (D512): a chevron that turns, the name, the member count
/// and the group's two actions, over a hairline. No fill: the name
/// brightens under the pointer, and the actions, dimmed until then, come
/// up to full strength.
fn group_header(
    ui: &mut Ui,
    theme: &Palette,
    (name, key): (&str, &str),
    collapsed: bool,
    count: usize,
) -> HeaderAction {
    let mut action = HeaderAction::None;
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, HEADER_HEIGHT), Sense::click());
    // Salted by the collapse key, which no two sections share (a made
    // "Sliders" and a scene's own are apart).
    let id = ui.scope_id().with(("group-header", key));
    let near = ui.rect_contains_pointer(rect);
    let color = widgets::hover_fill(ui, response.id, near, theme.text_muted, theme.text);
    // Collapsed points right; open points down: a quarter turn.
    let turn = super::motion::toggle(ui.ctx(), id, !collapsed, super::motion::QUICK);
    icons::paint_rotated(
        ui.painter(),
        egui::Rect::from_center_size(
            egui::pos2(rect.left() + 8.0, rect.center().y),
            Vec2::splat(icons::DISCLOSURE),
        ),
        Icon::ChevronRight,
        theme::rgb(theme.text_faint),
        turn * 0.25,
    );
    let end = header_name(ui, rect, rect.left() + 20.0, name, color);
    ui.painter().text(
        egui::pos2(end + 7.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        count.to_string(),
        egui::FontId::new(10.5, egui::FontFamily::Proportional),
        theme::rgb(theme.text_faint),
    );
    header_rule(ui, theme, rect);
    widgets::accessible(
        ui,
        &response,
        egui::Role::Button,
        &format!("{name}, {}", if collapsed { "collapsed" } else { "open" }),
        None,
        egui::CornerRadius::same(theme::radius()),
    );
    if response.clicked() {
        action = HeaderAction::Toggle;
    }
    // The two actions sit over the right end of the header and take their
    // clicks before the header does.
    let buttons = egui::Rect::from_min_max(
        egui::pos2(rect.right() - 48.0, rect.top()),
        egui::pos2(rect.right(), rect.bottom() - 1.0),
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(buttons)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
        |ui| {
            if !near {
                ui.multiply_opacity(0.5);
            }
            if header_action(
                ui,
                theme,
                Icon::Dice,
                "Random: move every control in this group to a random value",
            )
            .clicked()
            {
                action = HeaderAction::Random;
            }
            if header_action(
                ui,
                theme,
                Icon::Reset,
                "Default: return every control in this group to its default",
            )
            .clicked()
            {
                action = HeaderAction::Default;
            }
        },
    );
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use strobe_io::{Armed, Engine, Target};

    #[test]
    fn a_rows_map_item_arms_learn_for_that_controls_name() -> Result<()> {
        let mut engine = Engine::default();
        arm_learn(&mut engine, (Some("zoom".to_string()), None));
        assert_eq!(
            engine.armed(),
            Some(&Armed::New(Target::control("zoom"))),
            "a scene control arms its own name"
        );
        arm_learn(&mut engine, (None, Some("master".to_string())));
        assert_eq!(
            engine.armed(),
            Some(&Armed::New(Target::meta("master"))),
            "a meta control arms a meta target"
        );
        engine.cancel_learn();
        arm_learn(&mut engine, (None, None));
        assert_eq!(engine.armed(), None, "no choice arms nothing");
        Ok(())
    }
}

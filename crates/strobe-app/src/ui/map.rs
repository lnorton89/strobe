// ============================================================================
// Module:       strobe_app::ui::map
// Description:  The MAP pane: OSC, MIDI and game controllers, the activity
//               monitor,
//               the Performance Macro set, and the mapping list with learn,
//               in the form grammar.
//
// Dependencies: egui; strobe-io (Engine, Mapping, Target, State); super::{
//               form, model, theme, widgets, icon}, crate::{remote, commands}
// ============================================================================

//! The Mappings pane (UI_DESIGN section 15, D177), in `super::form`'s
//! grammar (UI review step 2, D467).
//!
//! Learn first, then adjust:
//!
//! ```text
//! Mappings
//! Drive scenes from MIDI controllers, game controllers and OSC ...
//! (a banner while learn is armed, or when a source is already mapped)
//! Sources      [ Add a mapping                               [Add...]   ]
//!              [ CC 21 ch 1 [nanoKONTROL2] (Resolved) [>] (on) [Learn][x]]
//! Macros       [ Speed  (Resolved)              [>] [Pin] [Learn] [x]   ]
//!              [   SCENE speed . CC 21 ch 1                              ]
//! Activity     [ 12.3s  CC 21 = 64  ch 1  [nanoKONTROL2]  applied  x37  ]
//! OSC          [ OSC input  (Listening on 127.0.0.1:9000)          (on) ]
//!              [ Port                                          [9000]   ]
//! MIDI         [ MIDI input ...                                    (on) ]
//!              [ nanoKONTROL2  (Connected)                         (on) ]
//! Gamepads     [ Game controllers ...                              (on) ]
//!              [ Xbox Controller  (Connected)                      (on) ]
//! ```
//!
//! What a show reaches for comes first; the connections, set up once, come
//! last.
//!
//! Every row says its state in a word and an icon, never colour alone
//! (resolved, unavailable, broken, disabled, learning, conflict). A mapping
//! to a control the playing scene does not have is **unavailable**, kept,
//! and says which control it is waiting for. A macro's or a mapping's
//! options open under its row, in an inset card, from its disclosure
//! button.
//!
//! Learn is the primary path: choose the target (*Add...*, or *Learn* on an
//! existing row), then move a fader, press a pad or send an OSC message. The
//! pane edits mappings and macros in place (they are the operator's data and
//! the mapper's own); everything that touches a worker, a file or the
//! scene goes back to the app as an [`Action`].

use super::form::{self, Row};
use super::model::{Action, AddKind, MapUi, Model};
use super::theme::{self, SPACE_MD, SPACE_XS};
use super::widgets::{self, Tone};
use crate::color::Rgb;
use crate::commands::CommandId;
use crate::icon::Icon;
use crate::palette::Palette;
use crate::remote::{Evaluated, OscState, Remote};
use crate::workspace::Pane;
use egui::Ui;
use egui_material3::MaterialNumberField;
use strobe_io::engine::Armed;
use strobe_io::gamepad::{AxisMode, MAX_SPEED};
use strobe_io::target::{Resolution, State};
use strobe_io::{ButtonMode, Curve, Encoder, Mapping, OscSettings, Source, Takeover, Target};
use strobe_scene::control::{ControlBank, ControlKind};

/// Activity lines drawn (the log keeps more).
const ACTIVITY_LINES: usize = 8;

/// The width of a short field: a port, a cue number.
const SHORT_FIELD: f32 = 80.0;

/// The width of a number field in a settings row.
const NUMBER_FIELD: f32 = 84.0;

/// The width of a select in a settings row.
const SELECT: f32 = 160.0;

/// The width of a name or address field.
const FIELD: f32 = 180.0;

/// The icon and colour that say a state.
pub fn state_look(theme: &Palette, state: State) -> (Icon, Rgb) {
    match state {
        State::Resolved => (Icon::Check, theme.success),
        State::Unavailable => (Icon::Info, theme.text_muted),
        State::Broken => (Icon::Error, theme.danger),
        State::Disabled => (Icon::Close, theme.text_faint),
        State::Learning => (Icon::Refresh, theme.accent),
        State::Conflict => (Icon::Warning, theme.warning),
    }
}

/// A row's words for a state: its title, then the state as a chip.
fn with_state<'a>(row: Row<'a>, theme: &Palette, resolution: &'a Resolution) -> Row<'a> {
    let (icon, colour) = state_look(theme, resolution.state);
    row.status(icon, resolution.state.label(), colour)
}

/// The disclosure button that opens or closes a row's options.
fn disclosure(ui: &mut Ui, theme: &Palette, open: bool) -> bool {
    let (icon, tip) = if open {
        (Icon::ChevronDown, "Hide the options")
    } else {
        (Icon::ChevronRight, "Show the options")
    };
    widgets::icon_button(ui, theme, icon, tip).clicked()
}

/// Draws the pane's contents.
pub fn show(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let Model {
        remote: panel,
        controls,
        meta,
        ui: ui_state,
        ..
    } = model;
    if widgets::pane_header(ui, theme, Icon::Mapping, Pane::Map.title(), |_| {}) {
        ui_state.panes.close(Pane::Map);
    }
    let scene = controls.as_deref();
    let meta = meta.as_deref();
    let eval = panel.remote.evaluated(scene, meta, panel.presets);
    let presets = panel.presets;
    let remote = &mut *panel.remote;
    let map = &mut *panel.ui;
    let bindings = panel.bindings;
    disarm_deletions(map, remote, ui.ctx().cumulative_frame_nr());
    egui::ScrollArea::vertical()
        .id_salt("map-scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            form::page(
                ui,
                theme,
                "",
                Some(
                    "Drive scenes from MIDI controllers, game controllers and OSC: choose what \
                     to control, then move a fader or a stick, press a pad or a button, or send \
                     a message.",
                ),
                |ui| {
                    // What a show uses first, what is set up once last.
                    learn_banner(ui, theme, remote);
                    let targets = Targets {
                        scene,
                        meta,
                        presets,
                    };
                    mappings_group(ui, theme, remote, map, &eval, &targets);
                    macros_group(ui, theme, remote, map, &eval, bindings);
                    activity_group(ui, theme, remote);
                    osc_group(ui, theme, remote, map, actions);
                    midi_group(ui, theme, remote, actions);
                    pads_group(ui, theme, remote, actions);
                    ui.add_space(theme::SPACE_LG);
                },
            );
        });
}

/// What the add form can pick from.
struct Targets<'a> {
    scene: Option<&'a ControlBank>,
    meta: Option<&'a ControlBank>,
    presets: &'a [String],
}

// ---------------------------------------------------------------- learn

/// Takes back a deletion armed for a second press when the pane was not
/// drawn in the frame before this one (it was closed, or another page was
/// showing), or the macro it names is gone: a stray Enter on return must
/// not delete something the person no longer sees armed.
fn disarm_deletions(map: &mut MapUi, remote: &Remote, frame: u64) {
    if map.drawn_frame.saturating_add(1) < frame {
        map.confirm_remove = None;
        map.confirm_forget = None;
        map.confirm_mapping = None;
    }
    map.drawn_frame = frame;
    if let Some(id) = map.confirm_remove
        && remote.engine.macros.get(id).is_none()
    {
        map.confirm_remove = None;
    }
    if let Some(index) = map.confirm_mapping
        && index >= remote.engine.mappings.len()
    {
        map.confirm_mapping = None;
    }
}

/// How long learn waits for a message before it gives up, so a controller
/// touched much later does not bind silently (U-19).
pub const LEARN_SECONDS: f64 = 20.0;

/// Whether the armed learn should be dropped now: it has waited
/// [`LEARN_SECONDS`], or it was armed while the MAP pane showed and that
/// pane has been left. Tracks what it saw in `map`; call it every frame.
pub fn learn_should_end(map: &mut MapUi, armed: Option<&Armed>, in_map: bool, now: f64) -> bool {
    let Some(armed) = armed else {
        map.learn_seen = None;
        return false;
    };
    match &map.learn_seen {
        Some((seen, since, from_map)) if seen == armed => {
            now - since >= LEARN_SECONDS || (*from_map && !in_map)
        }
        Some(_) | None => {
            map.learn_seen = Some((armed.clone(), now, in_map));
            false
        }
    }
}

/// Whether Esc this frame ends the armed learn: only when one is armed, so
/// an Esc with nothing to cancel is left for the rest of the shell (U-19).
pub fn escape_ends_learn(escape: bool, armed: Option<&Armed>) -> bool {
    escape && armed.is_some()
}

/// Drops an armed learn that has waited too long, whose pane was left, or
/// that Esc ended (U-19).
pub fn guard_learn(model: &mut Model<'_>, in_map: bool, now: f64, escape: bool) {
    let map = &mut *model.remote.ui;
    let engine = &mut model.remote.remote.engine;
    if escape_ends_learn(escape, engine.armed())
        || learn_should_end(map, engine.armed(), in_map, now)
    {
        engine.cancel_learn();
        map.learn_seen = None;
    }
}

/// Why `source` cannot be learned beside `held`: it is taken, or one of the
/// two is a 14-bit fader whose second controller is the other (P-30).
fn taken(source: &Source, held: &Mapping) -> String {
    let (source_label, holder) = (source.label(), held.target.label());
    if held.source.overlaps(source) {
        format!("{source_label} is already mapped to {holder}.")
    } else if held.has_second(source) {
        format!("{source_label} is the second half of the 14-bit fader mapped to {holder}.")
    } else {
        format!(
            "This row is 14-bit, so {source_label} also reads {}, which is already mapped to {holder}.",
            held.source.label()
        )
    }
}

/// The banner shown while learn is armed, or a learned source is taken.
fn learn_banner(ui: &mut Ui, theme: &Palette, remote: &mut Remote) {
    let engine = &mut remote.engine;
    if let Some(conflict) = engine.conflict().cloned() {
        let message = engine
            .mappings
            .get(conflict.existing)
            .map_or_else(String::new, |held| taken(&conflict.source, held));
        let mut answer = None;
        ui.add_space(SPACE_MD);
        widgets::banner(ui, theme, Tone::Warning, &message, |ui| {
            if widgets::button(ui, theme, None, "Cancel").clicked() {
                answer = Some(false);
            }
            if widgets::button(ui, theme, None, "Replace")
                .on_hover_text("Remove the old mapping and bind this source to the new target")
                .clicked()
            {
                answer = Some(true);
            }
        });
        if let Some(replace) = answer {
            remote.learned = engine.resolve_conflict(replace);
        }
        return;
    }
    let Some(armed) = engine.armed().cloned() else {
        return;
    };
    let what = match &armed {
        Armed::New(target) => learn_name(target),
        Armed::Relearn(index) => engine
            .mappings
            .get(*index)
            .map_or_else(String::new, |m| learn_name(&m.target)),
    };
    let mut cancel = false;
    ui.add_space(SPACE_MD);
    widgets::banner(
        ui,
        theme,
        Tone::Info,
        &format!(
            "Learning {what}: move a fader or a stick, press a pad or a button, or send an OSC \
             message."
        ),
        |ui| {
            cancel = widgets::button(ui, theme, None, "Cancel").clicked();
        },
    );
    if cancel {
        engine.cancel_learn();
    }
}

// ---------------------------------------------------------- connections

fn osc_group(
    ui: &mut Ui,
    theme: &Palette,
    remote: &Remote,
    map: &mut MapUi,
    actions: &mut Vec<Action>,
) {
    let mut settings: OscSettings = remote.osc.clone();
    let mut changed = false;
    form::group(ui, theme, "OSC", |group| {
        let listening;
        let (icon, word, colour) = match &remote.osc_state {
            OscState::Listening(addr) => {
                listening = format!("Listening on {addr}");
                (Icon::Check, listening.as_str(), theme.success)
            }
            OscState::Off if settings.enabled => (Icon::Info, "Starting", theme.text_muted),
            OscState::Off => (Icon::Info, "Off", theme.text_muted),
            OscState::Error(_) => (Icon::Error, "Cannot listen", theme.danger),
        };
        let mut row = Row::new("OSC input")
            .status(icon, word, colour)
            .description(
                "Listen for OSC messages over UDP. Only this computer can send to it unless every \
             network interface is allowed.",
            );
        if let OscState::Error(why) = &remote.osc_state {
            row = row.note(why, theme.danger);
        }
        changed |= group.toggle(row, &mut settings.enabled).changed();
        group.row(Row::new("Port"), |ui| {
            let saved = settings.port.to_string();
            if let Some(typed) = committed_field(
                ui,
                theme,
                &mut map.port_text,
                &saved,
                ("Port", "9000"),
                SHORT_FIELD,
            ) && let Ok(port) = typed.parse::<u16>()
                && port != settings.port
            {
                settings.port = port;
                changed = true;
            }
        });
        let mut row = Row::new("All network interfaces").description(
            "Accept OSC from other computers. OSC has no password: anyone who can reach this \
             port can change scenes, move controls and black out the projector.",
        );
        if remote.osc.all_interfaces && remote.osc.enabled {
            row = row.note(
                "Anyone on this network can send commands to the show.",
                theme.warning,
            );
        }
        changed |= group.toggle(row, &mut settings.all_interfaces).changed();
        changed |= group
            .toggle(
                Row::new("Built-in /strobe/... addresses").description(
                    "/strobe/control/<name>, /strobe/meta/<name>, /strobe/cmd/<id>, \
                     /strobe/cue/<n>, /strobe/fav/<n>, /strobe/preset/<name> and \
                     /strobe/macro/<name> work with no mapping. A mapping for an address \
                     always wins.",
                ),
                &mut settings.builtin,
            )
            .changed();
        feedback_rows(group, theme, remote, map, &mut settings, &mut changed);
        if remote.osc != remote.osc_saved {
            group.block(|ui| {
                ui.label(
                    egui::RichText::new("Running with command-line settings; they are not saved.")
                        .font(theme::description_font())
                        .color(theme::rgb(theme.text_muted)),
                );
            });
        }
    });
    if changed {
        actions.push(Action::SetOsc(settings));
    }
}

/// OSC feedback out (D209): on or off, host and port, and where it is going.
fn feedback_rows(
    group: &mut form::Group<'_>,
    theme: &Palette,
    remote: &Remote,
    map: &mut MapUi,
    settings: &mut OscSettings,
    changed: &mut bool,
) {
    let status = if let Some(to) = remote.feedback.target() {
        let dropped = remote.feedback.dropped();
        if dropped > 0 {
            format!(
                "Sending to {to} ({dropped} values dropped: the network is slower than the show)."
            )
        } else {
            format!("Sending to {to}.")
        }
    } else {
        String::new()
    };
    let mut row = Row::new("Send feedback").description(
        "Send the controls, meta, blackout and cue back out on the same /strobe/... \
         addresses, so a TouchOSC layout or motorised faders follow the show. Only changes \
         are sent, at most 30 times a second.",
    );
    if let Some(why) = &remote.feedback.note {
        row = row.note(why, theme.danger);
    } else if !status.is_empty() {
        row = row.note(&status, theme.text_muted);
    }
    *changed |= group.toggle(row, &mut settings.feedback).changed();
    group.row(
        Row::new("Feedback address").description("Where feedback goes: a host and its port."),
        |ui| {
            // Right to left: the port first, then the colon, then the host.
            let saved = settings.feedback_port.to_string();
            if let Some(typed) = committed_field(
                ui,
                theme,
                &mut map.feedback_port_text,
                &saved,
                ("Feedback port", "9001"),
                SHORT_FIELD,
            ) && let Ok(number) = typed.parse::<u16>()
                && number != settings.feedback_port
            {
                settings.feedback_port = number;
                *changed = true;
            }
            ui.label(egui::RichText::new(":").color(theme::rgb(theme.text_muted)));
            if let Some(typed) = committed_field(
                ui,
                theme,
                &mut map.feedback_host_text,
                &settings.feedback_host,
                ("Feedback host", "127.0.0.1"),
                FIELD,
            ) {
                settings.feedback_host = typed;
                *changed = true;
            }
        },
    );
}

/// A one-line field editing the setting `saved`: while it has focus it
/// holds what is typed, and otherwise it shows `saved`. Returns what was
/// typed, trimmed, on the frame focus leaves it (Enter or a click away),
/// when that differs from `saved`.
fn committed_field(
    ui: &mut Ui,
    theme: &Palette,
    text: &mut String,
    saved: &str,
    (name, hint): (&str, &str),
    width: f32,
) -> Option<String> {
    let edit = form::field(ui, theme, name, text, hint, width);
    // What was typed is read before the field goes back to the setting: on
    // the frame focus leaves, `has_focus` is already false, and resetting
    // first threw the edit away (the port snapped back and nothing was sent).
    let typed = text.trim();
    let committed = (edit.lost_focus() && !form::escaped(ui, &edit) && typed != saved)
        .then(|| typed.to_string());
    if !edit.has_focus() && text != saved {
        text.clear();
        text.push_str(saved);
    }
    committed
}

fn midi_group(ui: &mut Ui, theme: &Palette, remote: &Remote, actions: &mut Vec<Action>) {
    form::group(ui, theme, "MIDI", |group| {
        let mut enabled = remote.midi.enabled;
        let mut row = Row::new("MIDI input").description(
            "Open the MIDI input devices that are plugged in. Plugging one in later works too.",
        );
        let unavailable;
        if !remote.workers_running() {
            row = row.note(
                "MIDI devices are not opened in this mode (a screenshot or test run).",
                theme.text_muted,
            );
        } else if let Some(why) = &remote.midi_note {
            unavailable = format!("MIDI is not available here: {why}");
            row = row.note(&unavailable, theme.warning);
        }
        if group.toggle(row, &mut enabled).changed() {
            actions.push(Action::SetMidiEnabled(enabled));
        }
        if !remote.workers_running() {
            return;
        }
        let found = match remote.devices.len() {
            0 if remote.midi.enabled && remote.midi_note.is_none() => {
                "No MIDI input devices found.".to_string()
            }
            0 => String::new(),
            1 => "1 device found.".to_string(),
            count => format!("{count} devices found."),
        };
        let mut row = Row::new("Devices");
        if !found.is_empty() {
            row = row.description(&found);
        }
        group.row(row, |ui| {
            if widgets::button(ui, theme, Some(Icon::Refresh), "Rescan")
                .on_hover_text(
                    "Look at the MIDI ports again and retry a device that failed to open",
                )
                .clicked()
            {
                actions.push(Action::RescanMidi);
            }
        });
        for device in &remote.devices {
            let (icon, word, colour) = if device.connected {
                (Icon::Check, "Connected", theme.success)
            } else if device.disabled {
                (Icon::Close, "Off", theme.text_faint)
            } else if device.error.is_some() {
                (Icon::Error, "Could not open", theme.danger)
            } else {
                (Icon::Info, "Opening", theme.text_muted)
            };
            let mut row = Row::new(&device.key).status(icon, word, colour);
            if let Some(error) = &device.error {
                row = row.note(error, theme.danger);
            } else if device.name != device.key {
                row = row.description(&device.name);
            }
            let mut used = !device.disabled;
            if group.toggle(row, &mut used).changed() {
                actions.push(Action::SetMidiDevice(device.key.clone(), used));
            }
        }
        let dropped;
        let mut feedback = remote.midi.feedback;
        let mut row = Row::new("Send MIDI feedback")
            .enabled(remote.midi.enabled)
            .description(
                "Send each mapped control back to its device, so motorised faders, LED rings \
                 and pad lights show the show. Only for mappings on a named device.",
            );
        if remote.midi_feedback.running() && remote.midi_feedback.dropped() > 0 {
            dropped = format!(
                "{} feedback message(s) dropped: the devices did not keep up.",
                remote.midi_feedback.dropped()
            );
            row = row.note(&dropped, theme.text_muted);
        }
        if group.toggle(row, &mut feedback).changed() {
            actions.push(Action::SetMidiFeedback(feedback));
        }
    });
}

/// Game controllers (D1320): on or off, and the ones that are there.
fn pads_group(ui: &mut Ui, theme: &Palette, remote: &Remote, actions: &mut Vec<Action>) {
    form::group(ui, theme, "Gamepads", |group| {
        let mut enabled = remote.gamepad.enabled;
        let mut row = Row::new("Game controllers").description(if cfg!(windows) {
            "Listen to Xbox, PlayStation and Switch controllers. Windows sends them only to the \
             program in front, so they work while a Strobe window has the keyboard."
        } else {
            "Listen to Xbox, PlayStation and Switch controllers."
        });
        let unavailable;
        if !remote.workers_running() {
            row = row.note(
                "Game controllers are not opened in this mode (a screenshot or test run).",
                theme.text_muted,
            );
        } else if let Some(why) = &remote.pads_note {
            unavailable = format!("Not available here: {why}");
            row = row.note(&unavailable, theme.warning);
        } else if enabled && remote.pads.is_empty() {
            row = row.note(
                "None found. Plug one in or pair it; its mappings wait for it.",
                theme.text_muted,
            );
        }
        if group.toggle(row, &mut enabled).changed() {
            actions.push(Action::SetPadsEnabled(enabled));
        }
        for pad in &remote.pads {
            let (icon, word, colour) = if pad.disabled {
                (Icon::Close, "Off", theme.text_faint)
            } else {
                (Icon::Check, "Connected", theme.success)
            };
            let row = Row::new(&pad.key).status(icon, word, colour);
            let mut used = !pad.disabled;
            if group.toggle(row, &mut used).changed() {
                actions.push(Action::SetPad(pad.key.clone(), used));
            }
        }
    });
}

// ------------------------------------------------------------- activity

fn activity_group(ui: &mut Ui, theme: &Palette, remote: &mut Remote) {
    let mut clear = false;
    form::group(ui, theme, "Activity", |group| {
        if remote.activity.is_empty() {
            group.block(|ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "Nothing heard yet. Move a fader or a stick, press a pad or a \
                             button, or send an OSC message and it appears here with what it did.",
                        )
                        .font(theme::description_font())
                        .color(theme::rgb(theme.text_muted)),
                    )
                    .wrap(),
                );
            });
            return;
        }
        let dropped = format!("{} dropped.", remote.dropped);
        let mut row = Row::new("Recent messages");
        if remote.dropped > 0 {
            row = row.description(&dropped);
        }
        group.row(row, |ui| {
            clear = widgets::button(ui, theme, None, "Clear").clicked();
        });
        group.block(|ui| {
            for line in remote.activity.lines().rev().take(ACTIVITY_LINES) {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_MD;
                    ui.label(
                        egui::RichText::new(format!("{:7.1}s", line.at))
                            .monospace()
                            .color(theme::rgb(theme.text_faint)),
                    );
                    ui.label(
                        egui::RichText::new(&line.text)
                            .monospace()
                            .color(theme::rgb(theme.text)),
                    );
                    if !line.result.is_empty() {
                        let colour = if line.result.starts_with("unmapped")
                            || line.result.starts_with("unavailable")
                        {
                            theme.text_muted
                        } else {
                            theme.success
                        };
                        ui.label(
                            egui::RichText::new(&line.result)
                                .font(theme::description_font())
                                .color(theme::rgb(colour)),
                        );
                    }
                    if line.count > 1 {
                        ui.label(
                            egui::RichText::new(format!("x{}", line.count))
                                .font(theme::description_font())
                                .color(theme::rgb(theme.text_muted)),
                        );
                    }
                });
            }
        });
    });
    if clear {
        remote.activity.clear();
    }
}

// -------------------------------------------------------------- macros

fn macros_group(
    ui: &mut Ui,
    theme: &Palette,
    remote: &mut Remote,
    map: &mut MapUi,
    eval: &Evaluated,
    bindings: &crate::commands::Bindings,
) {
    let mut remove = None;
    let mut learn = None;
    let mut forget = None;
    // A reorder: by a row's arrows (keyboard: Tab to one, Enter) or a drag.
    let mut moved: Option<(u32, usize)> = None;
    form::group(ui, theme, "Macros", |group| {
        if remote.engine.macros.is_empty() && remote.engine.macros.unreadable().is_empty() {
            group.block(|ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "No macros yet. Right-click a control and pin it, or press Add... \
                             above. Until then the strip along the bottom shows the scene's \
                             first controls.",
                        )
                        .font(theme::description_font())
                        .color(theme::rgb(theme.text_muted)),
                    )
                    .wrap(),
                );
            });
            return;
        }
        let ids: Vec<u32> = remote.engine.macros.all().iter().map(|m| m.id).collect();
        let last = ids.len().saturating_sub(1);
        for (position, id) in ids.iter().copied().enumerate() {
            let Some(found) = remote.engine.macros.get(id).cloned() else {
                continue;
            };
            let resolution = eval.macros.get(position).cloned().unwrap_or(Resolution {
                state: State::Unavailable,
                reason: String::new(),
            });
            let sources: Vec<String> = remote
                .mappings_for_macro(id)
                .map(|m| m.source.label())
                .collect();
            let sources = if sources.is_empty() {
                "nothing mapped to it".to_string()
            } else {
                sources.join(", ")
            };
            let what = format!(
                "{} {}  ·  {sources}",
                found.target.badge(),
                found.target.label()
            );
            let reason = (!resolution.reason.is_empty() && resolution.state != State::Resolved)
                .then(|| {
                    if resolution.state == State::Unavailable {
                        format!("Unavailable in this scene: {}", resolution.reason)
                    } else {
                        resolution.reason.clone()
                    }
                });
            // What it reaches here, through which name, and who it fights
            // (D713): the reason when it is not working, else the reach.
            let (inspected, fights) = eval
                .inspections
                .get(position)
                .map(|inspection| reach_line(inspection, &remote.engine.macros))
                .unwrap_or_default();
            let note = match (&reason, fights) {
                (Some(reason), _) => Some((format!("{reason}. {inspected}"), theme.text_muted)),
                (None, true) => Some((inspected, theme.warning)),
                (None, false) if inspected.is_empty() => None,
                (None, false) => Some((inspected, theme.text_muted)),
            };
            let mut row = with_state(Row::new(&found.name), theme, &resolution).description(&what);
            if let Some((text, colour)) = &note {
                row = row.note(text, *colour);
            }
            let selected = map.selected_macro == Some(id);
            let learning = remote.engine.is_learning_target(&Target::Macro { id });
            let mut pinned = found.pinned;
            let mut buttons_left = f32::INFINITY;
            let ((), rect) = group.row_rect(row, |ui| {
                if map.confirm_remove == Some(id) {
                    if widgets::button(ui, theme, Some(Icon::Close), "Delete for good").clicked() {
                        remove = Some(id);
                    }
                    if widgets::button(ui, theme, None, "Keep").clicked() {
                        map.confirm_remove = None;
                    }
                } else if widgets::icon_button(ui, theme, Icon::Close, "Delete this macro")
                    .clicked()
                {
                    map.confirm_remove = Some(id);
                }
                // Right to left: later, then earlier, so they read up, down.
                if move_button(
                    ui,
                    theme,
                    id,
                    Icon::ArrowDown,
                    "Move later",
                    position < last,
                ) {
                    moved = Some((id, position + 2));
                }
                if move_button(ui, theme, id, Icon::ArrowUp, "Move earlier", position > 0) {
                    moved = Some((id, position.saturating_sub(1)));
                }
                if widgets::tool_button(
                    ui,
                    theme,
                    Icon::Mapping,
                    "Learn",
                    learning,
                    "Then move a fader or a stick, press a pad or a button, or send an OSC message",
                )
                .clicked()
                {
                    learn = Some(id);
                }
                if widgets::tool_button(
                    ui,
                    theme,
                    Icon::Star,
                    if pinned { "Pinned" } else { "Pin" },
                    pinned,
                    "Pinned macros are on the strip along the bottom",
                )
                .clicked()
                {
                    pinned = !pinned;
                }
                if disclosure(ui, theme, selected) {
                    map.selected_macro = if selected { None } else { Some(id) };
                }
                buttons_left = ui.min_rect().left();
            });
            // The drag takes the row up to its buttons, never over them: an
            // area sensing drags laid over a button after it took the
            // button's press, so no button on the row answered a click.
            let handle = egui::Rect::from_min_max(
                rect.min,
                egui::pos2(buttons_left.min(rect.right()), rect.bottom()),
            );
            if let Some(dropped) = drag_row(group.ui(), theme, rect, handle, id, position) {
                moved = Some(dropped);
            }
            if pinned != found.pinned {
                remote.engine.macros.set_pinned(id, pinned);
            }
            if selected {
                group.block(|ui| {
                    ui.push_id(("macro-options", id), |ui| {
                        form::inset(ui, theme, |options| {
                            macro_options(options, theme, remote, id);
                            macro_key_row(options, theme, remote, map, id, bindings);
                        });
                    });
                });
            }
        }
        // Macros this version cannot read: kept as written, never dropped
        // by the loader (D713). Only the operator deletes one.
        let broken = state_look(theme, State::Broken);
        for (index, kept) in remote.engine.macros.unreadable().iter().enumerate() {
            let title = kept.name().unwrap_or("Unnamed macro");
            let note = format!("Kept exactly as written, and does nothing: {}", kept.reason);
            let row = Row::new(title)
                .status(broken.0, State::Broken.label(), broken.1)
                .description("This version of Strobe cannot read this macro.")
                .note(&note, theme.text_muted);
            group.row(row, |ui| {
                if map.confirm_forget == Some(index) {
                    if widgets::button(ui, theme, None, "Keep").clicked() {
                        map.confirm_forget = None;
                    }
                    if widgets::button(ui, theme, Some(Icon::Close), "Delete for good")
                        .on_hover_text("It cannot be read back: a newer Strobe wrote it")
                        .clicked()
                    {
                        forget = Some(index);
                    }
                } else if widgets::icon_button(ui, theme, Icon::Close, "Delete this macro")
                    .clicked()
                {
                    map.confirm_forget = Some(index);
                }
            });
        }
    });
    if let Some((id, to)) = moved {
        remote.engine.macros.move_to(id, to);
    }
    if let Some(index) = forget {
        remote.engine.macros.forget_unreadable(index);
        map.confirm_forget = None;
    }
    if let Some(id) = remove {
        remote.engine.macros.remove(id);
        map.confirm_remove = None;
        if map.selected_macro == Some(id) {
            map.selected_macro = None;
        }
    }
    if let Some(id) = learn {
        let target = Target::Macro { id };
        if remote.engine.is_learning_target(&target) {
            remote.engine.cancel_learn();
        } else {
            remote.engine.arm_new(target);
        }
    }
}

/// One of a macro row's arrows. Its id is the macro's, not the row's
/// (D783): pressed from the keyboard, the focus moves with the macro, so a
/// second Enter moves the same macro on instead of swapping the pair back.
fn move_button(
    ui: &mut Ui,
    theme: &Palette,
    id: u32,
    icon: Icon,
    tip: &'static str,
    enabled: bool,
) -> bool {
    let scope = egui::UiBuilder::new().scope_id(move_button_id(id, tip));
    ui.scope_builder(scope, |ui| {
        ui.add_enabled_ui(enabled, |ui| {
            widgets::icon_button(ui, theme, icon, tip).clicked()
        })
        .inner
    })
    .inner
}

/// The scope of macro `id`'s arrow `tip`, the same wherever its row is.
fn move_button_id(id: u32, tip: &str) -> egui::Id {
    egui::Id::unique(("macro-move", id, tip))
}

/// A macro being dragged to a new place in the list (D713).
struct MacroDrag(u32);

/// Lets the macro row in `rect` be dragged by `handle`, the row left of
/// its buttons, and takes a dragged macro dropped on it: above its middle
/// lands before it, below lands after. Returns the macro dropped and
/// where, as [`strobe_io::MacroSet::move_to`] counts.
fn drag_row(
    ui: &mut Ui,
    theme: &Palette,
    rect: egui::Rect,
    handle: egui::Rect,
    id: u32,
    position: usize,
) -> Option<(u32, usize)> {
    let response = ui.interact(
        handle,
        egui::Id::unique(("macro-drag", id)),
        egui::Sense::drag(),
    );
    if response.drag_started() {
        response.dnd_set_drag_payload(MacroDrag(id));
    }
    let response = if response.hovered() {
        response.on_hover_cursor(egui::CursorIcon::Grab)
    } else {
        response
    };
    let dragged = response.dnd_hover_payload::<MacroDrag>()?;
    let pointer = ui.input(|i| i.pointer.interact_pos())?;
    let before = pointer.y < rect.center().y;
    // The line where it would land; none over itself.
    if dragged.0 != id {
        let y = if before { rect.top() } else { rect.bottom() };
        ui.painter().hline(
            rect.x_range(),
            y,
            egui::Stroke::new(2.0, theme::rgb(theme.accent)),
        );
    }
    let dropped = response.dnd_release_payload::<MacroDrag>()?;
    let to = if before { position } else { position + 1 };
    Some((dropped.0, to))
}

/// The line that says what a macro reaches in the playing scene (D713):
/// the control and the name that found it, or the names tried, and the
/// macros it fights. The flag is whether it fights any.
fn reach_line(
    inspection: &strobe_io::macros::Inspection,
    macros: &strobe_io::MacroSet,
) -> (String, bool) {
    use strobe_io::macros::Reach;
    use strobe_io::target::BankId;
    let mut line = match &inspection.reach {
        Reach::Control { at, name, alias } => {
            let bank = match at.bank {
                BankId::Scene => "the scene's",
                BankId::Meta => "the meta",
            };
            match alias {
                Some(alias) => format!("Reaches {bank} control \"{name}\", through \"{alias}\"."),
                None => format!("Reaches {bank} control \"{name}\"."),
            }
        }
        Reach::NotAControl => String::new(),
        Reach::Missing { tried, .. } => {
            let names: Vec<String> = tried.iter().map(|n| format!("\"{n}\"")).collect();
            format!(
                "Tried {}; kept until a scene that has it plays.",
                names.join(", ")
            )
        }
    };
    let rivals: Vec<String> = inspection
        .conflicts
        .iter()
        .filter_map(|id| macros.get(*id))
        .map(|m| format!("\"{}\"", m.name))
        .collect();
    if !rivals.is_empty() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&format!(
            "Conflict: macro {} drives the same control; the last to move wins.",
            rivals.join(", ")
        ));
    }
    (line, !rivals.is_empty())
}

/// A macro's keyboard key (D228): shown, captured from the next key
/// pressed, or cleared. A key a command holds is refused, so a shortcut
/// never stops working because a macro took it.
fn macro_key_row(
    group: &mut form::Group<'_>,
    theme: &Palette,
    remote: &mut Remote,
    map: &mut MapUi,
    id: u32,
    bindings: &crate::commands::Bindings,
) {
    use super::keys::{Capture, captured};
    use crate::commands::{Chord, CommandId};
    let current = remote.engine.macros.get(id).and_then(|m| m.key.clone());
    let capturing = map.key_capture == Some(id);
    if capturing {
        match captured(group.ui().ctx()) {
            Capture::Waiting => {}
            Capture::Cancel => map.key_capture = None,
            Capture::Chord(chord) => {
                map.key_capture = None;
                let holder = CommandId::ALL
                    .into_iter()
                    .find(|command| bindings.chord(*command) == Some(chord));
                match holder {
                    Some(command) => {
                        map.key_problem = Some(format!(
                            "{} is the shortcut for {}; choose another key, or change that \
                             shortcut in Settings.",
                            chord.label(),
                            command.name()
                        ));
                    }
                    None => {
                        map.key_problem = None;
                        remote.engine.macros.set_key(id, Some(chord.label()));
                    }
                }
            }
        }
    }
    let capturing = map.key_capture == Some(id);
    let mut row = Row::new("Key").description(
        "Held, the macro goes to the top of its reach; let go, to the bottom. Through its \
         glide, if it has one.",
    );
    let problem = map.key_problem.clone();
    if let Some(problem) = &problem {
        row = row.note(problem, theme.warning);
    }
    let mut set = false;
    let mut clear = false;
    group.row(row, |ui| {
        if !capturing {
            if current.is_some() && widgets::button(ui, theme, None, "Clear").clicked() {
                clear = true;
            }
            if widgets::button(ui, theme, None, "Set").clicked() {
                set = true;
            }
        }
        let (shown, colour) = if capturing {
            ("press a key (Esc cancels)".to_string(), theme.warning)
        } else {
            (
                current
                    .as_deref()
                    .and_then(Chord::parse)
                    .map_or_else(|| "none".to_string(), Chord::label),
                theme.accent,
            )
        };
        widgets::keycap(ui, theme, &shown, colour);
    });
    if set {
        map.key_capture = Some(id);
        map.key_problem = None;
    }
    if clear {
        remote.engine.macros.set_key(id, None);
    }
}

fn macro_options(group: &mut form::Group<'_>, theme: &Palette, remote: &mut Remote, id: u32) {
    let Some(mut found) = remote.engine.macros.get(id).cloned() else {
        return;
    };
    let before = found.clone();
    group.row(Row::new("Name"), |ui| {
        form::field(
            ui,
            theme,
            "Macro name",
            &mut found.name,
            "Macro name",
            FIELD,
        );
    });
    group.toggle(
        Row::new("On").description("Off keeps the macro and its mappings, and does nothing."),
        &mut found.enabled,
    );
    let mut aliases = found.aliases.join(", ");
    group.row(
        Row::new("Also try").description(
            "If a scene has no control with this macro's name, these names are tried in \
             order. Nothing is ever matched by guessing.",
        ),
        |ui| {
            if form::field(
                ui,
                theme,
                "Other names",
                &mut aliases,
                "other names, comma separated",
                FIELD,
            )
            .changed()
            {
                found.aliases = aliases
                    .split(',')
                    .map(str::trim)
                    .filter(|a| !a.is_empty())
                    .map(str::to_string)
                    .collect();
            }
        },
    );
    // Reach: the part of the control's range a fader or knob covers (D210).
    let [mut low, mut high] = found.range.unwrap_or([0.0, 1.0]);
    group.row(
        Row::new("Reach").description(
            "The part of the control's range a mapped fader or knob covers: its bottom is the \
             low end and its top the high end.",
        ),
        |ui| {
            // Right to left: Full, the high end, "to", the low end.
            if found.range.is_some() && widgets::button(ui, theme, None, "Full").clicked() {
                low = 0.0;
                high = 1.0;
            }
            percent(ui, "Range to", "macro-range-high", &mut high);
            ui.label(egui::RichText::new("to").color(theme::rgb(theme.text_muted)));
            percent(ui, "Range from", "macro-range-low", &mut low);
        },
    );
    let range = Some([low, high]);
    // Glide: how long the control takes to follow (D227).
    let mut glide = found.glide.unwrap_or(0.0);
    group.row(
        Row::new("Glide").description(
            "How long the control takes to follow a fader, knob or key, so a jumpy fader moves \
             the picture smoothly. 0 follows at once.",
        ),
        |ui| {
            let field = ui.add(
                MaterialNumberField::new(&mut glide)
                    .id_salt("macro-glide")
                    .range(0.0..=strobe_io::macros::MAX_GLIDE)
                    .step(0.01)
                    .decimals(2)
                    .suffix("s")
                    .width(NUMBER_FIELD),
            );
            widgets::name_control(ui, field.id, "Glide seconds");
        },
    );
    let glide = (glide > 0.0).then_some(glide);
    // Colour: an identity for the card, from the theme's series.
    let mut colour = found.color;
    group.row(
        Row::new("Colour").description("The card's colour on the strip along the bottom."),
        |ui| {
            // Right to left: the swatches last first, then "none".
            for index in (0..strobe_io::macros::COLOURS).rev() {
                let fill = super::macros::macro_colour(theme, index);
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
                ui.painter()
                    .rect_filled(rect, egui::CornerRadius::same(4), theme::rgb(fill));
                if colour == Some(index) {
                    ui.painter().rect_stroke(
                        rect.expand(2.0),
                        egui::CornerRadius::same(5),
                        egui::Stroke::new(1.5, theme::rgb(theme.text)),
                        egui::StrokeKind::Outside,
                    );
                }
                widgets::accessible(
                    ui,
                    &response,
                    egui::Role::RadioButton,
                    &format!("Colour {}", index + 1),
                    Some(colour == Some(index)),
                    egui::CornerRadius::same(4),
                );
                if response.clicked() {
                    colour = Some(index);
                }
            }
            if widgets::text_button(ui, None, "None")
                .on_hover_text("The theme's accent")
                .clicked()
            {
                colour = None;
            }
        },
    );
    if found != before {
        remote.engine.macros.rename(id, &found.name);
        remote.engine.macros.set_enabled(id, found.enabled);
        remote.engine.macros.set_aliases(id, found.aliases);
    }
    if range != Some(before.range.unwrap_or([0.0, 1.0])) {
        remote.engine.macros.set_range(id, range);
    }
    if colour != before.color {
        remote.engine.macros.set_color(id, colour);
    }
    if glide != before.glide {
        remote.engine.macros.set_glide(id, glide);
    }
}

/// A fraction edited as a percentage: the field holds whole percent and
/// the fraction is written back only when the number changed.
fn percent(ui: &mut Ui, name: &str, id: &str, value: &mut f32) {
    let field = ui.add(
        MaterialNumberField::new(value)
            .id_salt(id)
            .range(0.0..=1.0)
            .step(0.01)
            .decimals(2)
            .formatter(|fraction| format!("{:.0}", fraction * 100.0))
            .parser(|text| text.parse::<f64>().ok().map(|percent| percent / 100.0))
            .suffix("%")
            .width(NUMBER_FIELD),
    );
    widgets::name_control(ui, field.id, name);
}

/// A two-decimal number between `low` and `high`, for a mapping's range
/// ends and press threshold.
fn fraction(ui: &mut Ui, name: &str, id: &str, value: &mut f32, (low, high): (f32, f32)) {
    let field = ui.add(
        MaterialNumberField::new(value)
            .id_salt(id)
            .range(low..=high)
            .step(0.01)
            .decimals(2)
            .width(NUMBER_FIELD),
    );
    widgets::name_control(ui, field.id, name);
}

// ------------------------------------------------------------ mappings

fn mappings_group(
    ui: &mut Ui,
    theme: &Palette,
    remote: &mut Remote,
    map: &mut MapUi,
    eval: &Evaluated,
    targets: &Targets<'_>,
) {
    let mut remove = None;
    let mut learn = None;
    // "Sources": the page is already titled Mappings, and each row is
    // named for the fader, pad or address it answers.
    form::group(ui, theme, "Sources", |group| {
        add_form(group, theme, remote, map, targets);
        if remote.engine.mappings.is_empty() {
            group.block(|ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "No mappings yet. OSC works without one too: send \
                             /strobe/control/<name> a number from 0 to 1.",
                        )
                        .font(theme::description_font())
                        .color(theme::rgb(theme.text_muted)),
                    )
                    .wrap(),
                );
            });
            return;
        }
        group.block(|ui| {
            let width = ui.available_width();
            form::field(
                ui,
                theme,
                "Search mappings",
                &mut map.search,
                "Search mappings",
                width,
            );
        });
        let needle = map.search.trim().to_lowercase();
        let keys = |devices: &[strobe_io::DeviceInfo]| -> Vec<String> {
            devices.iter().map(|d| d.key.clone()).collect()
        };
        let (midi_devices, pads) = (keys(&remote.devices), keys(&remote.pads));
        for index in 0..remote.engine.mappings.len() {
            let Some(row) = remote.engine.mappings.get(index) else {
                continue;
            };
            if !needle.is_empty() && !haystack(row).contains(&needle) {
                continue;
            }
            let resolution = eval.mappings.get(index).cloned().unwrap_or(Resolution {
                state: State::Unavailable,
                reason: String::new(),
            });
            let selected = map.selected == Some(index);
            let relearning = remote.engine.is_relearning(index);
            let just_learned = remote.learned == Some(index);
            let mapping = &mut remote.engine.mappings[index];
            let title = source_title(&mapping.source);
            let what = format!("-> {}  {}", mapping.target.badge(), mapping.target.label());
            let mut words = with_state(Row::new(&title), theme, &resolution).description(&what);
            if just_learned {
                words = words.note("Just learned.", theme.accent);
            } else if matches!(resolution.state, State::Unavailable | State::Broken)
                && !resolution.reason.is_empty()
            {
                words = words.note(&resolution.reason, theme.text_muted);
            }
            group.row(words, |ui| {
                if map.confirm_mapping == Some(index) {
                    if widgets::button(ui, theme, Some(Icon::Close), "Delete for good").clicked() {
                        remove = Some(index);
                    }
                    if widgets::button(ui, theme, None, "Keep").clicked() {
                        map.confirm_mapping = None;
                    }
                } else if widgets::icon_button(ui, theme, Icon::Close, "Delete this mapping")
                    .clicked()
                {
                    map.confirm_mapping = Some(index);
                }
                if widgets::tool_button(
                    ui,
                    theme,
                    Icon::Mapping,
                    "Learn",
                    relearning,
                    "Bind a different fader, stick, button or OSC message to this target",
                )
                .clicked()
                {
                    learn = Some(index);
                }
                form::toggle(ui, theme, &mut mapping.enabled, "Enabled")
                    .on_hover_text("Switch this mapping off without deleting it");
                if disclosure(ui, theme, selected) {
                    map.selected = if selected { None } else { Some(index) };
                }
            });
            if selected {
                group.block(|ui| {
                    ui.push_id(("mapping-options", index), |ui| {
                        form::inset(ui, theme, |options| {
                            let devices = if mapping.source.is_pad() {
                                &pads
                            } else {
                                &midi_devices
                            };
                            mapping_options(options, theme, mapping, devices);
                        });
                    });
                });
            }
        }
    });
    if let Some(index) = remove {
        remote.engine.mappings.remove(index);
        remote.learned = shifted_after_remove(remote.learned, index);
        remote.engine.cancel_learn();
        map.selected = None;
        map.confirm_mapping = None;
    }
    if let Some(index) = learn {
        if remote.engine.is_relearning(index) {
            remote.engine.cancel_learn();
        } else {
            remote.engine.arm_relearn(index);
        }
    }
}

/// Where a remembered mapping index points once the mapping at `removed`
/// is gone: nowhere if it was that one, one lower if it came after.
fn shifted_after_remove(held: Option<usize>, removed: usize) -> Option<usize> {
    match held {
        Some(i) if i == removed => None,
        Some(i) if i > removed => Some(i - 1),
        other => other,
    }
}

/// What search looks through.
fn haystack(mapping: &Mapping) -> String {
    format!(
        "{} {} {} {}",
        mapping.source.label(),
        mapping.source.device().unwrap_or(""),
        mapping.target.label(),
        mapping.name
    )
    .to_lowercase()
}

/// `CC 21 ch 1 [nanoKONTROL2]`.
fn source_title(source: &Source) -> String {
    match source.device() {
        Some(device) => format!("{}  [{device}]", source.label()),
        None if source.is_osc() => source.label(),
        None => format!("{}  [any device]", source.label()),
    }
}

fn mapping_options(
    group: &mut form::Group<'_>,
    theme: &Palette,
    mapping: &mut Mapping,
    devices: &[String],
) {
    if !mapping.source.is_osc() {
        group.row(
            Row::new("Device")
                .description("Answer this device only, or the same message from any."),
            |ui| {
                // The device names, with the mapping's own when it is not
                // among those heard now.
                let mut keys: Vec<String> = devices.to_vec();
                if let Some(own) = mapping.source.device()
                    && !keys.iter().any(|key| key == own)
                {
                    keys.push(own.to_string());
                }
                let mut chosen = mapping.source.device().map(str::to_string);
                let mut options: Vec<(Option<String>, &str)> = vec![(None, "Any device")];
                options.extend(keys.iter().map(|key| (Some(key.clone()), key.as_str())));
                if widgets::select(
                    ui,
                    "mapping-device",
                    "Device",
                    &mut chosen,
                    &options,
                    SELECT,
                )
                .changed()
                {
                    mapping.source = match chosen {
                        Some(device) => mapping.source.for_device(&device),
                        None => mapping.source.for_any_device(),
                    };
                    // What the other one held is not this one's to let go.
                    mapping.runtime = strobe_io::mapping::Runtime::default();
                }
            },
        );
    }
    group.row(
        Row::new("Range").description(
            "The part of the control's range the source reaches. A higher low than high \
             reverses it.",
        ),
        |ui| {
            // Right to left: the high end, "to", the low end.
            fraction(
                ui,
                "Range to",
                "mapping-range-high",
                &mut mapping.range[1],
                (0.0, 1.0),
            );
            ui.label(egui::RichText::new("to").color(theme::rgb(theme.text_muted)));
            fraction(
                ui,
                "Range from",
                "mapping-range-low",
                &mut mapping.range[0],
                (0.0, 1.0),
            );
        },
    );
    group.toggle(
        Row::new("Invert").description("The source's top drives the control's bottom."),
        &mut mapping.invert,
    );
    group.row(
        Row::new("Curve").description("How the source's travel maps onto the range."),
        |ui| {
            let options: Vec<(Curve, &str)> =
                Curve::ALL.into_iter().map(|c| (c, c.label())).collect();
            widgets::select(
                ui,
                "mapping-curve",
                "Curve",
                &mut mapping.curve,
                &options,
                SELECT,
            );
        },
    );
    axis_options(group, theme, mapping);
    if !mapping.is_rate() {
        takeover_row(group, mapping);
    }
    group.row(
        Row::new("Button").description(
            "Toggle flips the control on each press; momentary follows the button while it is \
             held.",
        ),
        |ui| {
            let options = [
                (ButtonMode::Toggle, ButtonMode::Toggle.label()),
                (ButtonMode::Momentary, ButtonMode::Momentary.label()),
            ];
            widgets::select(
                ui,
                "mapping-button",
                "Button",
                &mut mapping.button,
                &options,
                SELECT,
            );
        },
    );
    group.row(
        Row::new("Press at").description(
            "Where a fader counts as pressed when it drives a button, a command or a toggle.",
        ),
        |ui| {
            fraction(
                ui,
                "Press at",
                "mapping-threshold",
                &mut mapping.threshold,
                (0.05, 0.95),
            );
        },
    );
    if matches!(mapping.source, Source::MidiCc { .. }) {
        group.row(
            Row::new("Knob type").description(
                "Absolute for a fader or a knob with stops. An endless encoder sends clicks \
                 left and right instead, in one of three encodings.",
            ),
            |ui| {
                let options: Vec<(Encoder, &str)> =
                    Encoder::ALL.into_iter().map(|e| (e, e.label())).collect();
                widgets::select(
                    ui,
                    "mapping-encoder",
                    "Knob type",
                    &mut mapping.encoder,
                    &options,
                    SELECT,
                );
            },
        );
        if mapping.encoder.is_relative() {
            group.row(
                Row::new("Click size")
                    .description("How much of the control's reach one click moves it."),
                |ui| {
                    fraction(
                        ui,
                        "Click size",
                        "mapping-step",
                        &mut mapping.step,
                        (0.01, 0.25),
                    );
                },
            );
        } else {
            group.toggle(
                Row::new("14-bit").description(
                    "Pairs this controller with the one 32 above it for a finer fader.",
                ),
                &mut mapping.wide,
            );
        }
    }
    if matches!(mapping.source, Source::MidiNote { .. }) {
        group.toggle(
            Row::new("Velocity")
                .description("Follow how hard the key was struck instead of pressing a button."),
            &mut mapping.velocity,
        );
    }
}

/// What a fader does about being somewhere else than its control.
fn takeover_row(group: &mut form::Group<'_>, mapping: &mut Mapping) {
    group.row(
        Row::new("Fader").description(
            "Pickup ignores the fader until it reaches the control's value, so nothing jumps. \
             Jump follows at once.",
        ),
        |ui| {
            let options = [
                (Takeover::Pickup, Takeover::Pickup.label()),
                (Takeover::Jump, Takeover::Jump.label()),
            ];
            widgets::select(
                ui,
                "mapping-takeover",
                "Fader",
                &mut mapping.takeover,
                &options,
                SELECT,
            );
        },
    );
}

/// How a stick or trigger drives (D1321, D1322): nothing for any other
/// source.
fn axis_options(group: &mut form::Group<'_>, theme: &Palette, mapping: &mut Mapping) {
    let (Some(axis), Some(mut mode)) = (mapping.source.pad_axis(), mapping.axis_mode()) else {
        return;
    };
    group.row(
        Row::new(if axis.is_stick() { "Stick" } else { "Trigger" }).description(
            "Push to move: the control moves while it is pushed, further is faster, and stays \
             where it is let go. Follow position: letting go takes the control back.",
        ),
        |ui| {
            let options: Vec<(AxisMode, &str)> =
                AxisMode::ALL.into_iter().map(|m| (m, m.label())).collect();
            if widgets::select(ui, "mapping-axis", "Stick", &mut mode, &options, SELECT).changed() {
                mapping.axis = Some(mode);
            }
        },
    );
    if mode == AxisMode::Rate {
        group.row(
            Row::new("Speed")
                .description("How much of the control's range one second of full push covers."),
            |ui| {
                ui.label(egui::RichText::new("a second").color(theme::rgb(theme.text_muted)));
                fraction(
                    ui,
                    "Speed",
                    "mapping-speed",
                    &mut mapping.speed,
                    (0.05, MAX_SPEED),
                );
            },
        );
    }
    group.row(
        Row::new("Dead zone").description(
            "How much of its travel counts as rest. Raise it if the control drifts by itself.",
        ),
        |ui| {
            let mut zone = mapping.rest();
            let before = zone;
            fraction(ui, "Dead zone", "mapping-dead-zone", &mut zone, (0.0, 0.5));
            if zone != before {
                mapping.dead_zone = Some(zone);
            }
        },
    );
}

// ------------------------------------------------------------ add form

fn add_form(
    group: &mut form::Group<'_>,
    theme: &Palette,
    remote: &mut Remote,
    map: &mut MapUi,
    targets: &Targets<'_>,
) {
    let open = map.add.open;
    group.row(
        Row::new("Add a mapping").description(
            "Choose what to control, then move a fader or a stick, press a pad or a button, or \
             send an OSC message.",
        ),
        |ui| {
            if widgets::button(ui, theme, Some(Icon::Mapping), "Add...")
                .on_hover_text("Choose what to control, then learn what moves it")
                .clicked()
            {
                map.add.open = !open;
            }
        },
    );
    if !map.add.open {
        return;
    }
    group.block(|ui| {
        form::inset(ui, theme, |rows| {
            add_rows(rows, theme, remote, &mut map.add, targets);
        });
    });
}

/// The add form's rows: what kind of target, which one, and how to bind it.
fn add_rows(
    rows: &mut form::Group<'_>,
    theme: &Palette,
    remote: &mut Remote,
    form: &mut super::model::AddForm,
    targets: &Targets<'_>,
) {
    rows.row(Row::new("Control"), |ui| {
        let kinds = [
            AddKind::SceneControl,
            AddKind::Meta,
            AddKind::Command,
            AddKind::Cue,
            AddKind::Fav,
            AddKind::Preset,
            AddKind::Macro,
            AddKind::Deck,
            AddKind::DeckMode,
            AddKind::WindowLow,
            AddKind::WindowHigh,
        ];
        let options: Vec<(AddKind, &str)> = kinds.into_iter().map(|k| (k, kind_label(k))).collect();
        let mut kind = form.kind;
        if widgets::select(ui, "add-kind", "Control", &mut kind, &options, SELECT).changed() {
            form.kind = kind;
            form.text.clear();
        }
    });
    let hint = match form.kind {
        AddKind::SceneControl => {
            "A name the playing scene lacks is kept, and waits for a scene that has it."
        }
        AddKind::Meta => "One of the meta controls every scene has.",
        AddKind::Command => "A command, as the keyboard runs it.",
        AddKind::Cue => "A cue of the loaded playlist, counted from 1.",
        AddKind::Fav => "One of the fav slots under the preview.",
        AddKind::Preset => "A preset of the playing scene, by name.",
        AddKind::Macro => "One of the macros above.",
        AddKind::Deck => {
            "How much of the staged scene the output shows. Ignored while nothing is staged."
        }
        AddKind::DeckMode => {
            "Mix, Screen, Add, Multiply or Mask. A fader runs through them, a pad steps to the \
             next."
        }
        AddKind::WindowLow | AddKind::WindowHigh => {
            "An edge of the band of your own that controls can react to, set in Settings, Audio."
        }
    };
    rows.row(Row::new("Target").description(hint), |ui| match form.kind {
        AddKind::SceneControl => control_picker(ui, theme, form, targets.scene, "control name"),
        AddKind::Meta => control_picker(ui, theme, form, targets.meta, "meta control name"),
        AddKind::Command => {
            let options: Vec<(String, &str)> = CommandId::ALL
                .into_iter()
                .filter(|c| c.mappable())
                .map(|c| (c.id().to_string(), c.name()))
                .collect();
            let mut chosen = form.text.clone();
            if widgets::select(ui, "add-command", "Target", &mut chosen, &options, FIELD).changed()
            {
                form.text = chosen;
            }
        }
        AddKind::Cue => {
            form::field(
                ui,
                theme,
                "Cue number",
                &mut form.text,
                "cue number",
                SHORT_FIELD,
            );
        }
        AddKind::Fav => {
            let slots: Vec<String> = (1..=strobe_scene::preset::FAV_SLOTS)
                .map(|slot| slot.to_string())
                .collect();
            let options: Vec<(String, &str)> = slots
                .iter()
                .map(|slot| (slot.clone(), slot.as_str()))
                .collect();
            let mut chosen = form.text.clone();
            if widgets::select(ui, "add-fav", "Target", &mut chosen, &options, SHORT_FIELD)
                .changed()
            {
                form.text = chosen;
            }
        }
        AddKind::Preset => {
            if !targets.presets.is_empty() {
                let options: Vec<(String, &str)> = targets
                    .presets
                    .iter()
                    .map(|name| (name.clone(), name.as_str()))
                    .collect();
                // Picking fills the name field beside it; nothing stays chosen.
                let mut chosen = String::new();
                if widgets::select(
                    ui,
                    "add-preset",
                    "Target",
                    &mut chosen,
                    &options,
                    FIELD * 0.8,
                )
                .changed()
                {
                    form.text = chosen;
                }
            }
            form::field(
                ui,
                theme,
                "Preset name",
                &mut form.text,
                "preset name",
                FIELD * 0.8,
            );
        }
        AddKind::Deck => {
            ui.label("The staged deck's fader");
        }
        AddKind::DeckMode => {
            ui.label("The staged deck's blend mode");
        }
        AddKind::WindowLow | AddKind::WindowHigh => {
            ui.label("20 Hz to 16 kHz");
        }
        AddKind::Macro => {
            let labels: Vec<(String, String)> = remote
                .engine
                .macros
                .all()
                .iter()
                .map(|found| {
                    (
                        found.id.to_string(),
                        format!("{} (#{})", found.name, found.id),
                    )
                })
                .collect();
            let options: Vec<(String, &str)> = labels
                .iter()
                .map(|(id, label)| (id.clone(), label.as_str()))
                .collect();
            let mut chosen = form.text.clone();
            if widgets::select(ui, "add-macro", "Target", &mut chosen, &options, FIELD).changed() {
                form.text = chosen;
            }
        }
    });
    let bank = match form.kind {
        AddKind::SceneControl => targets.scene,
        AddKind::Meta => targets.meta,
        AddKind::Command
        | AddKind::Cue
        | AddKind::Fav
        | AddKind::Preset
        | AddKind::Macro
        | AddKind::Deck
        | AddKind::DeckMode
        | AddKind::WindowLow
        | AddKind::WindowHigh => None,
    };
    if let Some(dims) = components(bank, form) {
        rows.row(
            Row::new("Component").description("Which part of a pad or a colour the source moves."),
            |ui| {
                // Right to left: the last component first. The chosen one is
                // the filled button.
                for component in (0..dims).rev() {
                    let name = ["x or red", "y or green", "z or blue"][component.min(2)];
                    let chosen = usize::from(form.component) == component;
                    let response = if chosen {
                        widgets::primary_button(ui, theme, name)
                    } else {
                        widgets::button(ui, theme, None, name)
                    };
                    if response.clicked() {
                        form.component = component as u8;
                    }
                }
            },
        );
    }
    let target = form_target(form, targets);
    let can_macro = matches!(
        form.kind,
        AddKind::SceneControl | AddKind::Meta | AddKind::Command | AddKind::Preset
    );
    if can_macro {
        rows.toggle(
            Row::new("Pin it as a macro too").description(
                "A macro is a card on the strip along the bottom; it stays there when the \
                 scene changes.",
            ),
            &mut form.as_macro,
        );
    }
    let ready = target.is_some();
    rows.block(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let learn = ui
                .add_enabled_ui(ready, |ui| {
                    widgets::tool_button(
                        ui,
                        theme,
                        Icon::Mapping,
                        "Learn a source",
                        false,
                        "Then move a fader or a stick, press a pad or a button, or send an OSC message",
                    )
                })
                .inner;
            if learn.clicked()
                && let Some(target) = target.clone()
            {
                let mut armed = target.clone();
                if can_macro && form.as_macro {
                    let name = default_macro_name(&target);
                    let id = remote.engine.macros.pin(&name, target);
                    armed = Target::Macro { id };
                }
                remote.engine.arm_new(armed);
                form.open = false;
                form.text.clear();
            }
            if can_macro && form.as_macro {
                let pin = ui
                    .add_enabled_ui(ready, |ui| {
                        widgets::button(ui, theme, None, "Pin without a source")
                    })
                    .inner;
                if pin.clicked()
                    && let Some(target) = target
                {
                    let name = default_macro_name(&target);
                    remote.engine.macros.pin(&name, target);
                    form.open = false;
                    form.text.clear();
                }
            }
            if widgets::button(ui, theme, None, "Close").clicked() {
                form.open = false;
            }
        });
    });
    rows.ui().add_space(SPACE_XS);
}

fn kind_label(kind: AddKind) -> &'static str {
    match kind {
        AddKind::SceneControl => "Scene control",
        AddKind::Meta => "Meta control",
        AddKind::Command => "Command",
        AddKind::Cue => "Playlist cue",
        AddKind::Fav => "Fav slot",
        AddKind::Preset => "Preset",
        AddKind::Macro => "Macro",
        AddKind::Deck => "Staged deck fader",
        AddKind::DeckMode => "Staged deck blend mode",
        AddKind::WindowLow => "Frequency window: low edge",
        AddKind::WindowHigh => "Frequency window: high edge",
    }
}

/// A text field for a control name, with a picker over the controls of the
/// bank that is playing now. Typing a name the scene lacks is allowed: the
/// mapping waits as unavailable until a scene that has it plays.
fn control_picker(
    ui: &mut Ui,
    theme: &Palette,
    form: &mut super::model::AddForm,
    bank: Option<&ControlBank>,
    hint: &str,
) {
    // Right to left: the picker, then the field.
    if let Some(bank) = bank
        && !bank.defs().is_empty()
    {
        let options: Vec<(String, &str)> = bank
            .defs()
            .iter()
            .map(|def| (def.name.clone(), def.name.as_str()))
            .collect();
        // Picking fills the name field beside it; nothing stays chosen.
        let mut chosen = String::new();
        if widgets::select_with_placeholder(
            ui,
            "add-control",
            "Target",
            &mut chosen,
            &options,
            FIELD * 0.8,
            "Pick one",
        )
        .changed()
        {
            form.text = chosen;
            form.component = 0;
        }
    }
    // A typed name is a new control: its component starts over.
    if form::field(ui, theme, "Target name", &mut form.text, hint, FIELD * 0.8).changed() {
        form.component = 0;
    }
}

/// How many components the named control has, when it has more than one.
fn components(bank: Option<&ControlBank>, form: &super::model::AddForm) -> Option<usize> {
    let bank = bank?;
    let index = strobe_io::target::find_control(bank, form.text.trim(), &[])?;
    let def = bank.defs().get(index)?;
    matches!(def.kind, ControlKind::Xy(_) | ControlKind::Color { .. }).then_some(def.dims())
}

/// The target of a kind that names one by itself.
fn fader_target(kind: AddKind) -> Option<Target> {
    match kind {
        AddKind::Deck => Some(Target::Deck),
        AddKind::DeckMode => Some(Target::DeckMode),
        AddKind::WindowLow => Some(Target::Window {
            edge: strobe_io::WindowEdge::Low,
        }),
        AddKind::WindowHigh => Some(Target::Window {
            edge: strobe_io::WindowEdge::High,
        }),
        AddKind::SceneControl
        | AddKind::Meta
        | AddKind::Command
        | AddKind::Cue
        | AddKind::Fav
        | AddKind::Preset
        | AddKind::Macro => None,
    }
}

/// The target the form describes, if it is complete.
fn form_target(form: &super::model::AddForm, targets: &Targets<'_>) -> Option<Target> {
    if let Some(fader) = fader_target(form.kind) {
        return Some(fader);
    }
    let text = form.text.trim();
    if text.is_empty() {
        return None;
    }
    let component = |bank: Option<&ControlBank>| {
        let bank = bank?;
        let index = strobe_io::target::find_control(bank, text, &[])?;
        let def = bank.defs().get(index)?;
        matches!(def.kind, ControlKind::Xy(_) | ControlKind::Color { .. })
            .then(|| form.component.min(def.dims().saturating_sub(1) as u8))
    };
    match form.kind {
        AddKind::SceneControl => Some(Target::Control {
            name: text.to_string(),
            component: component(targets.scene),
        }),
        AddKind::Meta => Some(Target::Meta {
            name: text.to_string(),
            component: component(targets.meta),
        }),
        AddKind::Command => Some(Target::command(text)),
        AddKind::Cue => text
            .parse()
            .ok()
            .filter(|n| *n >= 1)
            .map(|number| Target::Cue { number }),
        AddKind::Fav => text.parse().ok().map(|slot| Target::FavSlot { slot }),
        AddKind::Preset => Some(Target::Preset {
            name: text.to_string(),
        }),
        AddKind::Macro => text.parse().ok().map(|id| Target::Macro { id }),
        AddKind::Deck | AddKind::DeckMode | AddKind::WindowLow | AddKind::WindowHigh => {
            fader_target(form.kind)
        }
    }
}

/// What the learn banner calls a target: a command by its label, as the
/// command palette and the macro strip do, not by its raw id.
pub(super) fn learn_name(target: &Target) -> String {
    match target {
        Target::Command { id } => {
            CommandId::from_id(id).map_or_else(|| target.label(), |c| c.name().to_string())
        }
        Target::Control { .. }
        | Target::Meta { .. }
        | Target::Cue { .. }
        | Target::FavSlot { .. }
        | Target::Preset { .. }
        | Target::Deck
        | Target::DeckMode
        | Target::Window { .. }
        | Target::Macro { .. }
        | Target::Action(_) => target.label(),
    }
}

fn default_macro_name(target: &Target) -> String {
    match target {
        Target::Control { name, .. } | Target::Meta { name, .. } | Target::Preset { name } => {
            name.clone()
        }
        Target::Command { id } => {
            CommandId::from_id(id).map_or_else(|| id.clone(), |c| c.name().to_string())
        }
        Target::Cue { number } => format!("Cue {number}"),
        Target::FavSlot { slot } => format!("Fav {slot}"),
        Target::Macro { id } => format!("Macro {id}"),
        Target::Action(_) | Target::Deck | Target::DeckMode | Target::Window { .. } => {
            target.label()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing;
    use anyhow::Result;

    #[test]
    fn a_deleted_mapping_does_not_move_just_learned() -> Result<()> {
        assert_eq!(
            shifted_after_remove(Some(3), 1),
            Some(2),
            "later rows shift down"
        );
        assert_eq!(
            shifted_after_remove(Some(1), 1),
            None,
            "the removed row is forgotten"
        );
        assert_eq!(
            shifted_after_remove(Some(0), 1),
            Some(0),
            "earlier rows stay"
        );
        assert_eq!(shifted_after_remove(None, 1), None, "nothing stays nothing");
        Ok(())
    }

    #[test]
    fn enter_twice_on_a_macros_move_later_moves_it_two_places() -> Result<()> {
        use strobe_io::Macro;
        let dir = std::env::temp_dir().join(format!("strobe-map-reorder-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let overrides = crate::remote::Overrides {
            workers: false,
            read_only: true,
            ..crate::remote::Overrides::default()
        };
        let mut remote = Remote::new(&dir, &overrides, std::time::Instant::now());
        for name in ["A", "B", "C"] {
            remote
                .engine
                .macros
                .add(Macro::new(name, Target::control(name)));
        }
        let names = |remote: &Remote| -> Vec<String> {
            remote
                .engine
                .macros
                .all()
                .iter()
                .map(|m| m.name.clone())
                .collect()
        };
        let ctx = egui::Context::default();
        let theme = theme::palette();
        let size = egui::vec2(900.0, 700.0);
        let mut map = MapUi::default();
        let bindings = crate::commands::Bindings::default();
        let key = |key: egui::Key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let mut frame = |remote: &mut Remote, events: Vec<egui::Event>| {
            testing::run(&ctx, testing::input(size, events), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let eval = remote.evaluate(None, None, &[]);
                    macros_group(ui, &theme, remote, &mut map, &eval, &bindings);
                });
            })
        };
        ctx.enable_accesskit();
        let first = frame(&mut remote, Vec::new());
        // The top row's "Move later", focused as Tab or a screen reader
        // would leave it.
        let tree = first
            .accesskit
            .ok_or_else(|| anyhow::anyhow!("no AccessKit tree"))?;
        let later = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.label() == Some("Move later"))
            .min_by(|(_, a), (_, b)| {
                let top = |node: &egui::accesskit::Node| node.bounds().map_or(f64::MAX, |b| b.y0);
                top(a).total_cmp(&top(b))
            })
            .map(|(id, _)| *id)
            .ok_or_else(|| anyhow::anyhow!("no Move later button"))?;
        frame(
            &mut remote,
            vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Focus,
                    target_node: later,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    data: None,
                },
            )],
        );
        frame(&mut remote, vec![key(egui::Key::Enter)]);
        assert_eq!(names(&remote), ["B", "A", "C"], "Enter moves A one place");
        frame(&mut remote, Vec::new());
        frame(&mut remote, vec![key(egui::Key::Enter)]);
        assert_eq!(
            names(&remote),
            ["B", "C", "A"],
            "the focus moved with A, so Enter again moves it on, not B back"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn esc_ends_an_armed_learn_and_only_that() {
        let armed = Armed::New(Target::control("zoom"));
        assert!(escape_ends_learn(true, Some(&armed)), "Esc cancels learn");
        assert!(!escape_ends_learn(false, Some(&armed)), "no key, no cancel");
        assert!(!escape_ends_learn(true, None), "nothing armed");
    }

    #[test]
    fn learn_that_is_left_armed_ends_after_a_wait_or_when_its_pane_is_left() -> Result<()> {
        let mut map = MapUi::default();
        let armed = Armed::New(Target::control("zoom"));
        assert!(
            !learn_should_end(&mut map, Some(&armed), true, 100.0),
            "just armed"
        );
        assert!(
            !learn_should_end(&mut map, Some(&armed), true, 100.0 + LEARN_SECONDS - 1.0),
            "still waiting"
        );
        assert!(
            learn_should_end(&mut map, Some(&armed), true, 100.0 + LEARN_SECONDS),
            "gives up after the wait"
        );
        let mut map = MapUi::default();
        assert!(!learn_should_end(&mut map, Some(&armed), true, 0.0));
        assert!(
            learn_should_end(&mut map, Some(&armed), false, 1.0),
            "armed in MAP, then MAP was left"
        );
        let mut map = MapUi::default();
        assert!(!learn_should_end(&mut map, Some(&armed), false, 0.0));
        assert!(
            !learn_should_end(&mut map, Some(&armed), false, 1.0),
            "armed from the Controls menu, it outlives MAP not showing"
        );
        assert!(
            !learn_should_end(&mut map, None, false, 2.0),
            "nothing armed, nothing to end"
        );
        assert!(map.learn_seen.is_none(), "and nothing is remembered");
        Ok(())
    }

    #[test]
    fn a_mappings_delete_asks_twice() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-map-del-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let overrides = crate::remote::Overrides {
            workers: false,
            read_only: true,
            ..crate::remote::Overrides::default()
        };
        let mut remote = Remote::new(&dir, &overrides, std::time::Instant::now());
        remote.engine.mappings.push(Mapping::new(
            Source::MidiCc {
                device: None,
                channel: 1,
                controller: 7,
            },
            Target::control("zoom"),
        ));
        let ctx = egui::Context::default();
        let theme = theme::palette();
        let mut map = MapUi::default();
        ctx.enable_accesskit();
        let frame = |remote: &mut Remote, map: &mut MapUi, events: Vec<egui::Event>| {
            testing::run(
                &ctx,
                testing::input(egui::vec2(900.0, 700.0), events),
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let eval = remote.evaluate(None, None, &[]);
                        let targets = Targets {
                            scene: None,
                            meta: None,
                            presets: &[],
                        };
                        mappings_group(ui, &theme, remote, map, &eval, &targets);
                    });
                },
            )
        };
        let find = |output: &testing::Pass, label: &str| -> Result<egui::Pos2> {
            let tree = output
                .accesskit
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("no AccessKit tree"))?;
            tree.nodes
                .iter()
                .filter(|(_, node)| node.label().is_some_and(|text| text.starts_with(label)))
                .filter_map(|(_, node)| node.bounds())
                .min_by(|a, b| a.y0.total_cmp(&b.y0))
                .map(|b| egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
                .ok_or_else(|| anyhow::anyhow!("no {label} button"))
        };
        let click = |at: egui::Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            [
                vec![egui::Event::PointerMoved(at)],
                vec![button(true)],
                vec![button(false)],
            ]
        };
        let shown = frame(&mut remote, &mut map, Vec::new());
        for events in click(find(&shown, "Delete this mapping")?) {
            frame(&mut remote, &mut map, events);
        }
        assert_eq!(
            remote.engine.mappings.len(),
            1,
            "one press on Delete keeps the mapping"
        );
        assert_eq!(map.confirm_mapping, Some(0), "and arms the second press");
        let shown = frame(&mut remote, &mut map, Vec::new());
        for events in click(find(&shown, "Keep")?) {
            frame(&mut remote, &mut map, events);
        }
        assert_eq!(map.confirm_mapping, None, "Keep takes the delete back");
        let shown = frame(&mut remote, &mut map, Vec::new());
        for events in click(find(&shown, "Delete this mapping")?) {
            frame(&mut remote, &mut map, events);
        }
        let shown = frame(&mut remote, &mut map, Vec::new());
        for events in click(find(&shown, "Delete for good")?) {
            frame(&mut remote, &mut map, events);
        }
        assert!(
            remote.engine.mappings.is_empty(),
            "Delete for good removes the mapping"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn a_mouse_click_on_a_macro_rows_buttons_reaches_them_past_the_drag() -> Result<()> {
        use strobe_io::Macro;
        let dir = std::env::temp_dir().join(format!("strobe-map-click-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let overrides = crate::remote::Overrides {
            workers: false,
            read_only: true,
            ..crate::remote::Overrides::default()
        };
        let mut remote = Remote::new(&dir, &overrides, std::time::Instant::now());
        for name in ["A", "B"] {
            remote
                .engine
                .macros
                .add(Macro::new(name, Target::control(name)));
        }
        let names = |remote: &Remote| -> Vec<String> {
            remote
                .engine
                .macros
                .all()
                .iter()
                .map(|m| m.name.clone())
                .collect()
        };
        let ctx = egui::Context::default();
        let theme = theme::palette();
        let size = egui::vec2(900.0, 700.0);
        let mut map = MapUi::default();
        let bindings = crate::commands::Bindings::default();
        let frame = |remote: &mut Remote, map: &mut MapUi, events: Vec<egui::Event>| {
            testing::run(&ctx, testing::input(size, events), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let eval = remote.evaluate(None, None, &[]);
                    macros_group(ui, &theme, remote, map, &eval, &bindings);
                });
            })
        };
        ctx.enable_accesskit();
        // Where a button labelled `label` sits on the top row.
        let find = |output: &testing::Pass, label: &str| -> Result<egui::Pos2> {
            let tree = output
                .accesskit
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("no AccessKit tree"))?;
            tree.nodes
                .iter()
                .filter(|(_, node)| node.label().is_some_and(|text| text.starts_with(label)))
                .filter_map(|(_, node)| node.bounds())
                .min_by(|a, b| a.y0.total_cmp(&b.y0))
                .map(|b| egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
                .ok_or_else(|| anyhow::anyhow!("no {label} button"))
        };
        let click = |at: egui::Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            [
                vec![egui::Event::PointerMoved(at)],
                vec![button(true)],
                vec![button(false)],
            ]
        };
        let first = frame(&mut remote, &mut map, Vec::new());
        let later = find(&first, "Move later")?;
        for events in click(later) {
            frame(&mut remote, &mut map, events);
        }
        assert_eq!(names(&remote), ["B", "A"], "a click on Move later moves A");
        let was = remote.engine.macros.all().first().map(|m| m.pinned);
        let shown = frame(&mut remote, &mut map, Vec::new());
        let pin = find(&shown, "Pin")?;
        for events in click(pin) {
            frame(&mut remote, &mut map, events);
        }
        assert_eq!(
            remote.engine.macros.all().first().map(|m| m.pinned),
            was.map(|pinned| !pinned),
            "a click on the pin toggle flips the top macro's pin"
        );
        let shown = frame(&mut remote, &mut map, Vec::new());
        let open = find(&shown, "Show")?;
        for events in click(open) {
            frame(&mut remote, &mut map, events);
        }
        assert!(
            map.selected_macro.is_some(),
            "a click on the disclosure opens the row"
        );
        // Delete is the Tab stop beside Move later: one press only arms it.
        let shown = frame(&mut remote, &mut map, Vec::new());
        let delete = find(&shown, "Delete this macro")?;
        for events in click(delete) {
            frame(&mut remote, &mut map, events);
        }
        assert_eq!(
            names(&remote),
            ["B", "A"],
            "one press on Delete keeps the macro"
        );
        let shown = frame(&mut remote, &mut map, Vec::new());
        for events in click(find(&shown, "Keep")?) {
            frame(&mut remote, &mut map, events);
        }
        assert_eq!(map.confirm_remove, None, "Keep takes the delete back");
        let shown = frame(&mut remote, &mut map, Vec::new());
        for events in click(find(&shown, "Delete this macro")?) {
            frame(&mut remote, &mut map, events);
        }
        let shown = frame(&mut remote, &mut map, Vec::new());
        for events in click(find(&shown, "Delete for good")?) {
            frame(&mut remote, &mut map, events);
        }
        assert_eq!(
            names(&remote),
            ["A"],
            "Delete for good removes the top macro, B"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn a_port_typed_into_a_settings_field_is_committed_when_it_loses_focus() -> Result<()> {
        let ctx = egui::Context::default();
        let theme = theme::palette();
        let size = egui::vec2(400.0, 200.0);
        let mut text = String::new();
        let mut committed = Vec::new();
        let field = egui::pos2(20.0, 12.0);
        let away = egui::pos2(300.0, 150.0);
        let click = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let frames = vec![
            vec![egui::Event::PointerMoved(field)],
            vec![click(field, true)],
            vec![click(field, false)],
            // Select what is there and type over it.
            vec![egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
            vec![egui::Event::Text("9100".to_string())],
            vec![egui::Event::PointerMoved(away)],
            vec![click(away, true)],
            vec![click(away, false)],
            Vec::new(),
        ];
        for events in frames {
            testing::run(&ctx, testing::input(size, events), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    if let Some(typed) =
                        committed_field(ui, &theme, &mut text, "9000", ("Port", "9000"), 80.0)
                    {
                        committed.push(typed);
                    }
                });
            });
        }
        assert_eq!(
            committed,
            vec!["9100".to_string()],
            "the new port is handed on once, not reset to the saved one first"
        );
        assert_eq!(text, "9000", "unfocused, the field shows the saved setting");
        Ok(())
    }

    #[test]
    fn an_armed_deletion_is_taken_back_when_the_pane_was_away_or_its_row_is_gone() -> Result<()> {
        use strobe_io::Macro;
        let dir = std::env::temp_dir().join(format!("strobe-map-disarm-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let overrides = crate::remote::Overrides {
            workers: false,
            read_only: true,
            ..crate::remote::Overrides::default()
        };
        let mut remote = Remote::new(&dir, &overrides, std::time::Instant::now());
        let id = remote
            .engine
            .macros
            .add(Macro::new("A", Target::control("A")));
        let mut map = MapUi {
            confirm_remove: Some(id),
            confirm_forget: Some(0),
            ..MapUi::default()
        };
        disarm_deletions(&mut map, &remote, 10);
        assert_eq!(
            (map.confirm_remove, map.confirm_forget),
            (None, None),
            "a pane first drawn at frame 10 was away before it"
        );
        map.confirm_remove = Some(id);
        disarm_deletions(&mut map, &remote, 11);
        assert_eq!(
            map.confirm_remove,
            Some(id),
            "drawn in the frame before: still armed"
        );
        disarm_deletions(&mut map, &remote, 13);
        assert_eq!(map.confirm_remove, None, "a gap of frames means closed");
        map.confirm_remove = Some(id + 100);
        disarm_deletions(&mut map, &remote, 14);
        assert_eq!(
            map.confirm_remove, None,
            "a macro that is no longer shown is not armed"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn the_learn_banner_names_a_command_by_its_label() {
        assert_eq!(
            learn_name(&Target::command("next_scene")),
            "Next scene",
            "the label, not the raw id"
        );
        assert_eq!(
            learn_name(&Target::command("no_such_command")),
            "command: no_such_command",
            "an unknown id falls back to the target's own label"
        );
    }
}

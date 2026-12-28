// ============================================================================
// Module:       strobe_app::ui::keys
// Description:  Turns egui key events into commands under the focus rule, and
//               carries each command out as an action or a presentation
//               change.
//
// Dependencies: egui; crate::commands; super::{model, browser}, crate::workspace
// ============================================================================

//! The keyboard, as the control window sees it.
//!
//! [`crate::commands`] owns the table of commands and the focus rule as pure
//! data. This module reads the key events egui collected this frame, asks
//! [`crate::commands::dispatch`] whether each may fire given where focus is,
//! and carries out what it names:
//!
//! - **runtime** commands (next, previous, hold, blackout, fullscreen, tap
//!   tempo) become [`Action`]s for the app to carry out after the frame;
//! - **presentation** commands (focus the search field, close the topmost
//!   pane) change the [`UiState`](super::state::UiState) directly.
//!
//! Keys pressed in the output window do not come through here; the app maps
//! those with the same table (`App::output_key`).

use super::model::{Action, Model};
use crate::colour_palettes::Act;
use crate::commands::{Bindings, Chord, CommandId, Focus, Key, dispatch_with};
use crate::workspace::Pane;
use egui::Context;

/// The Settings pane's shortcut editor between frames (D208). Not saved.
#[derive(Debug, Default)]
pub struct HotkeyEditor {
    /// The command waiting for its new key: every shortcut is off until a
    /// key is pressed or Esc cancels.
    pub capturing: Option<CommandId>,
    /// The last assignment the app refused: this command wanted this chord,
    /// which that command holds. The pane offers to move it.
    pub clash: Option<(CommandId, Chord, CommandId)>,
}

/// What the shortcut editor saw this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    /// No key yet.
    Waiting,
    /// This chord was pressed.
    Chord(Chord),
    /// Esc: give up.
    Cancel,
}

/// The first key pressed this frame, for the shortcut editor. Keys the
/// command table cannot hold are skipped.
pub fn captured(ctx: &Context) -> Capture {
    ctx.input(|input| {
        for event in &input.events {
            let egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            if *key == egui::Key::Escape {
                return Capture::Cancel;
            }
            if let Some(key) = key_from(*key) {
                return Capture::Chord(Chord {
                    key,
                    command: modifiers.command,
                    shift: modifiers.shift,
                    alt: modifiers.alt,
                });
            }
        }
        Capture::Waiting
    })
}

/// The most key presses handled in one frame, for commands and for macros
/// each; a held-down burst beyond this is not a performance gesture.
/// Releases are never capped (D402).
const MAX_PER_FRAME: usize = 8;

/// Maps an egui key to a command key: the named keys by hand, letters,
/// digits and function keys by their name (`A`, `7`, `F5`).
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "egui::Key has ~150 variants; the named ones are listed, every \
              other key is read from its name and ignored unless it is a \
              letter, a digit or a function key"
)]
pub fn key_from(key: egui::Key) -> Option<Key> {
    match key {
        egui::Key::Space => Some(Key::Space),
        egui::Key::ArrowLeft => Some(Key::Left),
        egui::Key::ArrowRight => Some(Key::Right),
        egui::Key::Escape => Some(Key::Escape),
        other => Key::parse(other.name()),
    }
}

/// A click or a drag on a slider, a card or a button leaves it focused, and
/// a focused widget keeps the arrows and Space for itself, so the cue keys
/// went dead after the first touch (U-13). On the pointer's release the
/// focus goes back to the show, unless it is a text edit, which keeps it
/// until Esc or Enter. Tab still walks the widgets and keeps them focused.
fn surrender_pointer_focus(ctx: &Context) {
    if ctx.text_edit_focused() {
        return;
    }
    let released = ctx.input(|i| i.pointer.any_released() && !i.key_pressed(egui::Key::Tab));
    if !released {
        return;
    }
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
}

/// How long the hint stays up after a cue key was kept by a focused widget.
const HINT_SECONDS: f64 = 4.0;

/// The sentence for the banner while the hint is up, and the time it ends.
pub fn swallowed_hint(
    swallowed: Option<(CommandId, f64)>,
    now: f64,
    bindings: &Bindings,
) -> Option<String> {
    let (command, until) = swallowed?;
    if now >= until {
        return None;
    }
    let key = bindings
        .chord(command)
        .map_or_else(|| "That key".to_owned(), Chord::label);
    Some(format!(
        "{key} went to the control you are on, so {} did not run. Esc or a click on the preview gives the show its keys back.",
        command.name().to_lowercase()
    ))
}

/// Reads this frame's key presses and runs the commands they invoke.
pub fn handle(ctx: &Context, model: &mut Model<'_>, modal_open: bool, actions: &mut Vec<Action>) {
    surrender_pointer_focus(ctx);
    let focus = Focus {
        text_edit: ctx.text_edit_focused(),
        widget: ctx.egui_wants_keyboard_input(),
        modal: modal_open,
    };
    let bindings = model.remote.bindings;
    // One Esc does one thing, the innermost (D1090). egui lets go of a
    // focused widget or text field on Esc before this runs, so the field is
    // already gone when the press is read: an Esc that finds the keyboard
    // gone from what had it last frame was that field's, and an Esc with a
    // popup or a select list open is the popup's. Neither also goes back a
    // view.
    let esc_taken = std::mem::replace(&mut model.ui.widget_had_focus, focus.widget)
        && !focus.widget
        || egui::Popup::is_any_open(ctx)
        || super::widgets::select_open(ctx);
    let mut commands: [Option<CommandId>; MAX_PER_FRAME] = [None; MAX_PER_FRAME];
    let mut count = 0;
    // Presses of keys that are no command, for the macros (D228). Their
    // releases are not counted: a dropped release leaves a macro up (D402).
    let mut loose_presses = 0;
    // The window lost focus this frame: no release may follow (D401).
    let mut focus_lost = false;
    // A cue key a focused widget kept this frame (U-13).
    let mut hint = None;
    ctx.input(|input| {
        for event in &input.events {
            if matches!(event, egui::Event::WindowFocused(false)) {
                focus_lost = true;
                continue;
            }
            let egui::Event::Key {
                key,
                pressed,
                repeat: false,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            let Some(key) = key_from(*key) else {
                continue;
            };
            let chord = Chord {
                key,
                command: modifiers.command,
                shift: modifiers.shift,
                alt: modifiers.alt,
            };
            let command = if *pressed && esc_taken && key == Key::Escape {
                None
            } else if *pressed {
                dispatch_with(chord, focus, bindings)
            } else {
                None
            };
            if *pressed
                && command.is_none()
                && let Some(swallowed) = crate::commands::swallowed(chord, focus, bindings)
            {
                hint = Some(swallowed);
            }
            if let Some(command) = command {
                if let Some(slot) = commands.get_mut(count) {
                    *slot = Some(command);
                    count += 1;
                }
                continue;
            }
            // A press into a text field or a modal is typing, not a macro.
            // A release always reaches the macro its press drove: the field
            // (the palette's, say) may have taken focus while the key was
            // held, and dropping the release would leave the macro up. The
            // edges are handled in the order they came, so a press and its
            // release in one frame leave the macro down.
            if *pressed {
                if focus.text_edit || focus.modal || loose_presses >= MAX_PER_FRAME {
                    continue;
                }
                loose_presses += 1;
            }
            macro_key(model, chord, *pressed, actions);
        }
    });
    for command in commands.into_iter().flatten() {
        run(command, model, actions);
    }
    track_hint(ctx, model, focus.widget, hint);
    if focus_lost {
        release_held_macros(model, actions);
    }
}

/// Starts, keeps or ends the swallowed-key hint (D1090). It starts on the
/// first cue key a keyboard-focused widget keeps, once for that widget (the
/// arrows nudging a slider are not a mistake to flag on every press), and it
/// ends as soon as no widget has the focus: Esc, a click or Tab away gave the
/// show its keys back, so "went to the control you are on" would be false.
fn track_hint(ctx: &Context, model: &mut Model<'_>, widget: bool, press: Option<CommandId>) {
    let focused = ctx.memory(|m| m.focused());
    let now = ctx.input(|i| i.time);
    let before = (model.ui.swallowed_key, model.ui.swallowed_for);
    let after = next_hint(before, widget, focused, press, now);
    (model.ui.swallowed_key, model.ui.swallowed_for) = after;
    if after.0 != before.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(HINT_SECONDS));
    }
}

/// The hint state after a frame: `(hint and its end, the widget it was said
/// for)`. Pure, so the rule is tested without a window.
type HintState = (Option<(CommandId, f64)>, Option<egui::Id>);

fn next_hint(
    state: HintState,
    widget: bool,
    focused: Option<egui::Id>,
    press: Option<CommandId>,
    now: f64,
) -> HintState {
    if !widget {
        return (None, None);
    }
    match press {
        Some(command) if state.1 != focused => (Some((command, now + HINT_SECONDS)), focused),
        Some(_) | None => state,
    }
}

/// Lets go of every macro a key is holding up. A window that loses focus
/// may never hear those keys' releases: winit reports none on macOS or
/// Wayland, and egui only forgets the keys were down (D401).
fn release_held_macros(model: &mut Model<'_>, actions: &mut Vec<Action>) {
    for (_, id) in model.ui.macro_keys_held.drain(..) {
        actions.push(Action::MacroKey { id, down: false });
    }
}

/// A key that is no command, pressed or let go: the macro whose key it is
/// goes up while it is held (D228). A release reaches the macro its press
/// drove, whatever modifiers changed meanwhile.
fn macro_key(model: &mut Model<'_>, chord: Chord, pressed: bool, actions: &mut Vec<Action>) {
    let held = &mut model.ui.macro_keys_held;
    if !pressed {
        held.retain(|(key, id)| {
            let released = *key == chord.key;
            if released {
                actions.push(Action::MacroKey {
                    id: *id,
                    down: false,
                });
            }
            !released
        });
        return;
    }
    if held.iter().any(|(key, _)| *key == chord.key) {
        return;
    }
    let found = model
        .remote
        .remote
        .engine
        .macros
        .all()
        .iter()
        .find(|m| m.enabled && m.key.as_deref().and_then(Chord::parse) == Some(chord))
        .map(|m| m.id);
    if let Some(id) = found {
        held.push((chord.key, id));
        actions.push(Action::MacroKey { id, down: true });
    }
}

/// Carries out one command.
pub fn run(command: CommandId, model: &mut Model<'_>, actions: &mut Vec<Action>) {
    match command {
        CommandId::NextScene => actions.push(Action::NextScene),
        CommandId::PrevScene => actions.push(Action::PrevScene),
        CommandId::ToggleHold => actions.push(Action::ToggleHold),
        CommandId::HoldOn => actions.push(Action::SetHold(true)),
        CommandId::HoldOff => actions.push(Action::SetHold(false)),
        CommandId::ExtendCue => actions.push(Action::ExtendCue),
        CommandId::RestartCue => actions.push(Action::RestartCue),
        CommandId::SkipSection => actions.push(Action::SkipSection),
        CommandId::TogglePause => actions.push(Action::TogglePause),
        CommandId::StepFrame => actions.push(Action::StepFrame),
        CommandId::RecordMoves => actions.push(Action::RecordMoves),
        CommandId::ClearMoves => actions.push(Action::ClearMoves),
        CommandId::ToggleBlackout => {
            actions.push(Action::SetBlackout(!model.transport.blackout));
        }
        CommandId::BlackoutOn => actions.push(Action::SetBlackout(true)),
        CommandId::BlackoutOff => actions.push(Action::SetBlackout(false)),
        CommandId::BlackoutFadeOn => actions.push(Action::SetBlackoutFade(true)),
        CommandId::BlackoutFadeOff => actions.push(Action::SetBlackoutFade(false)),
        CommandId::ToggleFullscreen => actions.push(Action::ToggleFullscreen),
        CommandId::Arrange(arrange) => actions.push(Action::ArrangeWindows(arrange)),
        CommandId::ToggleSidebar => {
            let labels = &mut model.ui.interface.sidebar_labels;
            *labels = !*labels;
        }
        CommandId::TapTempo => actions.push(Action::TapTempo),
        CommandId::Tempo(step) => actions.push(Action::StepTempo(step)),
        CommandId::PickWindow(pick) => actions.push(Action::SetAudioWindow(pick.window())),
        CommandId::NewSong => actions.push(Action::NewSong),
        CommandId::NextPalette => actions.push(Action::Palette(Act::Next)),
        CommandId::UndoControls => actions.push(Action::UndoControls),
        CommandId::BackToScene => actions.push(Action::BackToScene),
        CommandId::FocusBrowserSearch => {
            // From the Controls view of a scene with a filter, Ctrl+F is
            // that filter (U-21); anywhere else it is the library's search.
            let controls_here = model.ui.panes.shown_in(crate::workspace::Dock::Main)
                == Some(Pane::Controls)
                || (model.ui.panes.shown_in(crate::workspace::Dock::Main) != Some(Pane::Browser)
                    && model.ui.side_tab == super::side::SideTab::Controls);
            let filterable = model
                .controls
                .as_ref()
                .is_some_and(|bank| bank.defs().len() >= super::inspector::FILTER_FROM);
            if controls_here && filterable {
                model.ui.focus_control_filter = true;
            } else {
                model.ui.panes.open(Pane::Browser);
                model.ui.browser.focus_search = true;
            }
        }
        CommandId::CloseTopmostPane => {
            // Whether a pane was open to close does not change anything else.
            let _ = model.ui.panes.go_back();
        }
        CommandId::OpenPalette => model.ui.command_palette.toggle(),
        CommandId::GenerateControls => actions.push(Action::GenerateControls),
        CommandId::ToggleControlsView => toggle_controls_view(model),
        CommandId::ToggleTestCard => actions.push(Action::ToggleTestCard),
        CommandId::TakeStaged => actions.push(Action::DeckTake),
        CommandId::EjectStaged => actions.push(Action::ClosePreview),
        CommandId::StageNext => actions.push(Action::StageNext),
    }
}

/// Shows the Controls view, or the library from it (D291, D479). From any
/// other main view (Playlist, Mappings...) it shows Controls: someone
/// reaching for the controls wants them.
pub fn toggle_controls_view(model: &mut Model<'_>) {
    let controls_shown =
        model.ui.panes.shown_in(crate::workspace::Dock::Main) == Some(Pane::Controls);
    model.ui.panes.open(if controls_shown {
        Pane::Browser
    } else {
        Pane::Controls
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    /// One frame of a slider and a text field, with `events` arriving first;
    /// `grab` focuses the slider or the field at the end of the frame. Runs
    /// `surrender_pointer_focus` where the real frame runs it. Returns
    /// whether the slider and the field have focus afterwards.
    fn frame(ctx: &Context, events: Vec<egui::Event>, grab: Option<bool>) -> (bool, bool) {
        let raw = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 300.0),
            )),
            ..egui::RawInput::default()
        };
        let mut seen = (false, false);
        let mut value = 0.5_f32;
        let mut text = String::new();
        let mut output = ctx.run_ui(raw, |ui| {
            surrender_pointer_focus(&ui.ctx().clone());
            {
                let slider = ui.add(egui::Slider::new(&mut value, 0.0..=1.0));
                let field = ui.text_edit_singleline(&mut text);
                match grab {
                    Some(true) => slider.request_focus(),
                    Some(false) => field.request_focus(),
                    None => {}
                }
                seen = (slider.has_focus(), field.has_focus());
            }
        });
        output.textures_delta.clear();
        seen
    }

    fn release() -> egui::Event {
        egui::Event::PointerButton {
            pos: egui::pos2(10.0, 10.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn the_hint_is_said_once_per_focused_widget_and_ends_when_focus_goes() {
        let slider = Some(egui::Id::unique("slider"));
        let card = Some(egui::Id::unique("card"));
        let none: HintState = (None, None);
        let first = next_hint(none, true, slider, Some(CommandId::NextScene), 10.0);
        assert_eq!(first.0, Some((CommandId::NextScene, 10.0 + HINT_SECONDS)));
        let again = next_hint(first, true, slider, Some(CommandId::PrevScene), 11.0);
        assert_eq!(
            again, first,
            "a second press on the same widget is not said again"
        );
        let late = next_hint(first, true, slider, Some(CommandId::NextScene), 99.0);
        assert_eq!(late, first, "nor after the hint ran out");
        let other = next_hint(first, true, card, Some(CommandId::ToggleHold), 12.0);
        assert_eq!(
            other.0,
            Some((CommandId::ToggleHold, 12.0 + HINT_SECONDS)),
            "another widget"
        );
        let quiet = next_hint(none, true, slider, None, 10.0);
        assert_eq!(quiet, none, "no cue key, no hint");
        let gone = next_hint(first, false, None, None, 11.0);
        assert_eq!(
            gone, none,
            "Esc, a click or Tab away gives the keys back, so the hint ends"
        );
        let anew = next_hint(gone, true, slider, Some(CommandId::NextScene), 20.0);
        assert!(
            anew.0.is_some(),
            "the same widget focused again is said again"
        );
    }

    #[test]
    fn a_released_click_gives_the_slider_focus_back_to_the_show() -> Result<()> {
        // U-13: egui leaves a clicked widget focused, and a focused widget
        // keeps Space and the arrows. The release must let go of it.
        let ctx = Context::default();
        frame(&ctx, Vec::new(), None);
        let (slider, _) = frame(&ctx, Vec::new(), Some(true));
        assert!(slider, "set up: the slider has focus, as after a click");
        let (slider, _) = frame(&ctx, Vec::new(), None);
        assert!(slider, "and keeps it while nothing is released");
        let (slider, _) = frame(&ctx, vec![release()], None);
        assert!(
            !slider,
            "the release hands focus back, so Right is a cue key"
        );
        Ok(())
    }

    #[test]
    fn a_text_field_and_a_tab_walk_keep_their_focus_through_a_release() -> Result<()> {
        let ctx = Context::default();
        frame(&ctx, Vec::new(), None);
        let (_, field) = frame(&ctx, Vec::new(), Some(false));
        assert!(field, "set up: the field has focus");
        let (_, field) = frame(&ctx, vec![release()], None);
        assert!(field, "a text field keeps focus until Esc or Enter");

        let ctx = Context::default();
        frame(&ctx, Vec::new(), None);
        frame(&ctx, Vec::new(), Some(true));
        let tab = egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let (slider, _) = frame(&ctx, vec![tab, release()], None);
        assert!(slider, "a frame that pressed Tab keeps the widget focused");
        Ok(())
    }

    #[test]
    fn every_command_key_is_mapped_from_an_egui_key() {
        // The table's keys must all be reachable from egui, or a command
        // would exist and never fire.
        let egui_keys = [
            egui::Key::Space,
            egui::Key::ArrowLeft,
            egui::Key::ArrowRight,
            egui::Key::Escape,
            egui::Key::F11,
            egui::Key::B,
            egui::Key::E,
            egui::Key::R,
            egui::Key::F,
            egui::Key::T,
            egui::Key::K,
            egui::Key::L,
            egui::Key::Z,
            egui::Key::P,
            egui::Key::O,
        ];
        for command in CommandId::ALL {
            let Some(wanted) = command.chord().map(|chord| chord.key) else {
                continue;
            };
            assert!(
                egui_keys.iter().any(|k| key_from(*k) == Some(wanted)),
                "{} is bound to {wanted:?}, which no egui key maps to",
                command.name()
            );
        }
    }

    #[test]
    fn letters_digits_and_function_keys_read_from_their_names_and_the_rest_are_ignored() {
        assert_eq!(key_from(egui::Key::A), Some(Key::Letter('A')), "a letter");
        assert_eq!(
            key_from(egui::Key::B),
            Some(Key::B),
            "B keeps its own variant"
        );
        assert_eq!(key_from(egui::Key::Num7), Some(Key::Digit(7)), "a digit");
        assert_eq!(
            key_from(egui::Key::F5),
            Some(Key::Function(5)),
            "a function key"
        );
        assert_eq!(key_from(egui::Key::F11), Some(Key::F11), "F11");
        assert_eq!(key_from(egui::Key::Enter), None, "enter");
        assert_eq!(key_from(egui::Key::Tab), None, "tab");
        assert_eq!(key_from(egui::Key::Minus), None, "punctuation");
    }
}

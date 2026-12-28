// ============================================================================
// Module:       strobe_app::ui::help
// Description:  The help bar along the window's bottom edge: one line that
//               says what the control under the pointer does, or, with the
//               pointer elsewhere, what the main view is for.
//
// Dependencies: egui; super::{theme, widgets}, crate::workspace
// ============================================================================

//! The help bar (UI_DESIGN section 4, D284).
//!
//! Synesthesia keeps a thin bar under everything that explains the control
//! the pointer is on. Strobe's controls already carry tooltips; the bar
//! shows the same sentence where a person is already looking, so a tooltip
//! never has to cover the thing it describes.
//!
//! ## How a widget reaches it
//!
//! A control that has a tooltip calls [`hovered`] with the response and the
//! words. While the pointer is on the control, the words are copied into a
//! buffer that lives as long as the window does. The bar is drawn before the
//! panels above it, so it shows what the *previous* frame's hover said: a
//! frame behind, which no one can see, and it keeps the bar from reordering
//! the layout. The buffers are reused, so the only allocation per frame is
//! the text's own layout, as for every label.
//!
//! ## What it does not do
//!
//! It never carries anything a person must read: a failure, a refused
//! write, a question. Those are banners and modals (D260, D285). It is the first
//! thing dropped when the window is short, so BLACKOUT and the transport
//! strip keep their room ([`MIN_WINDOW_HEIGHT`]).

use super::theme::{self, SPACE_SM};
use super::widgets;
use crate::palette::Palette;
use crate::workspace::Pane;
use egui::{Response, Ui};
use std::cell::RefCell;

/// The bar's height.
pub const HEIGHT: f32 = 24.0;

/// Below this window height the bar is not drawn: the transport strip and
/// the macros need the room more.
pub const MIN_WINDOW_HEIGHT: f32 = 520.0;

/// The two lines of text: what the pointer is on now, and what it was on
/// when the bar was last drawn.
#[derive(Default)]
struct Hints {
    /// Set by controls as they are hovered this frame.
    next: String,
    /// What the bar draws: the previous frame's `next`.
    shown: String,
}

thread_local! {
    static HINTS: RefCell<Hints> = RefCell::new(Hints::default());
}

/// Says that `response`'s control does `text`, while the pointer is on it,
/// and returns the response with `text` as its tooltip too.
pub fn hovered(response: Response, text: &str) -> Response {
    if response.hovered() {
        say(text);
    }
    tooltip(response, text)
}

/// `response.on_hover_text(text)`, without its cost on the frames the
/// tooltip is not shown. egui turns the text into an owned `WidgetText`
/// before it knows whether the tooltip shows, which is one allocation per
/// widget per frame for every button with a tooltip (D800); here the label
/// is made only inside the tooltip. With AccessKit on, egui's own call
/// also names the widget for a screen reader, so that path is kept.
pub fn tooltip(response: Response, text: &str) -> Response {
    tooltip_with(response, || text)
}

/// [`tooltip`] with the text made by `text`, only on a frame the tooltip
/// shows (or AccessKit wants it): for a tooltip that is formatted.
pub fn tooltip_with<T: AsRef<str>>(response: Response, text: impl FnOnce() -> T) -> Response {
    if response.ctx.has_accesskit_node(response.id) {
        return response.on_hover_text(text().as_ref());
    }
    response.on_hover_ui(|ui| {
        // As egui's own: a tooltip whose text changes keeps its width.
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.add(egui::Label::new(text().as_ref()));
    })
}

/// Puts `text` on the bar for the next frame, unless a control already has
/// (the first to speak wins, and that is the innermost).
pub fn say(text: &str) {
    HINTS.with(|hints| {
        let mut hints = hints.borrow_mut();
        if hints.next.is_empty() {
            hints.next.push_str(text);
        }
    });
}

/// What the main view is for, for the bar when the pointer is on nothing in
/// particular.
fn idle(main: Option<Pane>) -> &'static str {
    match main {
        None => "The live preview. Pick a view on the rail.",
        Some(Pane::Browser) => {
            "Click a scene to make it live; Ctrl+L shows its controls. Ctrl+K opens every command."
        }
        Some(Pane::Controls) => {
            "Drag a control, or right-click it to make it react, map it to MIDI or pin it as a \
             macro. Ctrl+L goes back to the library."
        }
        Some(Pane::Import) => "Paste a Shadertoy URL or id, or drop a file: it becomes a scene.",
        Some(Pane::Playlist) => {
            "Open a playlist file, build one from library scenes, or generate one."
        }
        Some(Pane::Editor) => {
            "The scene's files. Save writes them; Save and reload shows the result."
        }
        Some(Pane::Map) => {
            "Map MIDI, a game controller or OSC to any control: press Add..., then move it."
        }
        Some(Pane::Diagnostics) => "What the machine and the show are doing, and the console.",
        Some(Pane::Settings) => {
            if crate::vr_settings::BUILT {
                "Output, audio, appearance, library, the LAN remote, projectors, AI, VR, shortcuts and About."
            } else {
                "Output, audio, appearance, library, the LAN remote, projectors, AI, shortcuts and About."
            }
        }
        Some(Pane::Inspector) => "The panel: preview, controls, playlist, presets and edit.",
    }
}

/// Draws the bar for a main view of `main`, and starts the next frame's
/// hover. Draws nothing in a window shorter than [`MIN_WINDOW_HEIGHT`].
/// `shown` is the operator's switch (D1367).
pub fn show(ui: &mut Ui, theme: &Palette, main: Option<Pane>, shown: bool) {
    // The hover the controls set last frame becomes what is drawn, and the
    // buffer for this frame's is emptied, keeping its capacity.
    HINTS.with(|hints| {
        let mut hints = hints.borrow_mut();
        let hints = &mut *hints;
        std::mem::swap(&mut hints.shown, &mut hints.next);
        hints.next.clear();
    });
    if !shown || ui.ctx().content_rect().height() < MIN_WINDOW_HEIGHT {
        return;
    }
    egui::Panel::bottom("help-bar")
        .exact_size(HEIGHT)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(theme::rgb(theme.app))
                .inner_margin(theme::margin_xy(SPACE_SM, 0.0)),
        )
        .show(ui, |ui| {
            let area = ui.max_rect();
            let font = egui::TextStyle::Small.resolve(ui.style());
            let (galley, colour) = HINTS.with(|hints| {
                let hints = hints.borrow();
                let (text, colour) = if hints.shown.is_empty() {
                    (idle(main), theme.text_faint)
                } else {
                    (hints.shown.as_str(), theme.text_muted)
                };
                (
                    widgets::truncated(ui, text, font, colour, area.width()),
                    colour,
                )
            });
            let pos = egui::pos2(area.left(), area.center().y - galley.size().y / 2.0);
            ui.painter().galley(pos, galley, theme::rgb(colour));
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::settings::SettingsPage;

    #[test]
    fn the_mappings_hint_names_the_button_that_is_there() {
        let hint = idle(Some(Pane::Map));
        assert!(hint.contains("Add"), "the button is Add...: {hint}");
        assert!(!hint.contains("Learn"), "no Learn button: {hint}");
    }

    #[test]
    fn the_settings_hint_names_every_page() {
        let hint = idle(Some(Pane::Settings)).to_lowercase();
        for page in SettingsPage::listed() {
            assert!(
                hint.contains(&page.title().to_lowercase()),
                "{} is missing from {hint:?}",
                page.title()
            );
        }
    }

    #[test]
    fn the_playlist_hint_does_not_talk_of_cues_that_are_not_there() {
        let hint = idle(Some(Pane::Playlist));
        assert!(
            !hint.contains("double-click") && !hint.contains("drag"),
            "an empty playlist has nothing to drag or double-click: {hint}"
        );
    }
}

// ============================================================================
// Module:       strobe_app::ui::modal
// Description:  The one confirmation dialog (an M3 dialog with its scrim).
//
// Dependencies: egui, egui_material3; crate::palette.
//               Ported from rustaman's `gui::ui::modal` (D5, D130).
// ============================================================================

//! Confirmations.
//!
//! **There is one modal, not several.** A single card asks whichever
//! question is pending, and there is no `egui::Window` anywhere in this app:
//! a window per question is how an app ends up with six dialogs of six
//! widths, three of them movable for no reason, and one that can be left
//! open behind the main window.
//!
//! Strobe uses it sparingly. UI_IMPLEMENTATION_PLAN section 14 says to avoid
//! modal error dialogs during performance, and routine actions (loading a
//! scene, blackout, moving a slider) never ask. The only question today is
//! the one that cannot be a banner because it changes files: importing a
//! shader that is already in the library (D113).
//!
//! ## What a confirmation has to say
//!
//! Three things: **what will happen** (in the words of the action, not "Are
//! you sure?"), **what it will happen to** (named the way the list named it),
//! and **what it costs** when that is not obvious. The confirming button
//! says what it does, never "OK".
//!
//! ## Escape cancels, Enter does not confirm a destructive action
//!
//! A dialog that can only be dismissed with the mouse interrupts typing, so
//! Escape cancels. Enter confirms only where the action is not destructive;
//! binding it to a destructive button means a stray keystroke while the card
//! is opening does the thing.

use crate::palette::Palette;
use egui::Key;
use egui_material3::MaterialDialog;
use egui_material3::dialog::{DialogCloseReason, DialogType};

/// The dialog's width: wide enough for a sentence naming a scene without
/// wrapping mid-name and for three answers in a row (D1153), narrow enough to read as a dialog rather than a page.
const CARD_WIDTH: f32 = 460.0;

/// The id the dialog is shown under: one at a time, so one id.
const DIALOG_ID: &str = "strobe-confirmation";

/// What a pending confirmation asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmation {
    /// The heading: what will happen, and to what.
    pub title: String,
    /// The body: what it costs.
    pub body: String,
    /// The confirming button's label.
    pub confirm: String,
    /// The cancelling button's label.
    pub cancel: String,
    /// Another way to do it, between the two, when there is one: a scene
    /// load's Preview (D1153). Never what Escape does.
    pub other: Option<String>,
    /// Whether the confirming action is destructive, which decides the
    /// button's colour and whether Enter confirms.
    pub destructive: bool,
}

/// What a person answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Do it.
    Confirm,
    /// Do nothing: the cancelling button, or Escape.
    Cancel,
    /// Do [`Confirmation::other`].
    Other,
}

impl Confirmation {
    /// Whether Enter should confirm rather than cancel: never for a
    /// destructive action.
    #[must_use]
    pub fn default_is_confirm(&self) -> bool {
        !self.destructive
    }
}

/// Draws the dialog for `question` over its scrim. Returns the answer once
/// given.
///
/// The M3 dialog draws its own scrim, takes the clicks that miss it, traps
/// focus and cancels on Escape. A click on the scrim does not dismiss it
/// (the old card did not either): a stray click during a show should not
/// answer a question about files.
pub fn draw(ctx: &egui::Context, theme: &Palette, question: &Confirmation) -> Option<Answer> {
    // The palette drives the M3 colours already (`ui::m3::scheme`).
    let _ = theme;
    let mut answer = None;
    // Open for as long as the question is pending: the caller drops the
    // question once it has an answer.
    let mut open = true;
    let mut dialog = MaterialDialog::new(egui::Id::unique(DIALOG_ID), &question.title, &mut open)
        .dialog_type(DialogType::Confirm)
        .supporting_text(&question.body)
        .max_width(CARD_WIDTH)
        .min_width(CARD_WIDTH)
        .dismiss_on_scrim(false)
        // It arrives with the M3 dialog transition, except under reduced
        // motion. (`quick(true)` here skipped the arrival for everyone.)
        .quick(crate::motion::reduced())
        .text_action(&question.cancel, || {});
    if let Some(other) = &question.other {
        dialog = dialog.text_action(other, || {});
    }
    let confirm = if question.other.is_some() { 2 } else { 1 };
    // Material 3 sets a destructive confirm as a text button in the error
    // colour. The same colour on the accent's fill could not be read (D1153).
    dialog = if question.destructive {
        dialog.destructive_action(&question.confirm, || {})
    } else {
        dialog.filled_action(&question.confirm, || {})
    };
    let response = dialog.show(ctx);
    match response.close_reason {
        Some(DialogCloseReason::Action(at)) if at == confirm => answer = Some(Answer::Confirm),
        Some(DialogCloseReason::Action(1)) => answer = Some(Answer::Other),
        Some(
            DialogCloseReason::Action(_)
            | DialogCloseReason::Escape
            | DialogCloseReason::Scrim
            | DialogCloseReason::CloseButton
            | DialogCloseReason::Content,
        ) => answer = Some(Answer::Cancel),
        None => {}
    }

    ctx.input(|input| {
        if input.key_pressed(Key::Escape) {
            answer = Some(Answer::Cancel);
        }
        if input.key_pressed(Key::Enter) && question.default_is_confirm() {
            answer = Some(Answer::Confirm);
        }
    });
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replace() -> Confirmation {
        Confirmation {
            title: "Replace \"fractal-tunnel\"?".to_string(),
            body: "This shader is already in the library.".to_string(),
            confirm: "Replace scene".to_string(),
            cancel: "Keep existing".to_string(),
            other: None,
            destructive: true,
        }
    }

    #[test]
    fn enter_never_confirms_a_destructive_action() {
        // A stray keystroke while the card is opening must not do the thing.
        assert!(!replace().default_is_confirm());
        let harmless = Confirmation {
            destructive: false,
            ..replace()
        };
        assert!(harmless.default_is_confirm(), "a harmless question may");
    }

    #[test]
    fn the_confirming_button_says_what_it_does() {
        let label = replace().confirm.to_lowercase();
        assert!(
            label != "ok" && label != "yes",
            "the button should name the action, got {label}"
        );
    }

    #[test]
    fn the_question_names_what_it_acts_on() {
        assert!(replace().title.contains("fractal-tunnel"));
    }

    /// Runs the card for one frame with `events` and returns its answer.
    fn answer_with(events: Vec<egui::Event>) -> Option<Answer> {
        let ctx = egui::Context::default();
        let theme = crate::palette::fallback().clone();
        crate::ui::theme::apply(&ctx, &theme, crate::ui::theme::Density::default());
        let question = replace();
        let mut answer = None;
        let _ = crate::ui::testing::run(
            &ctx,
            crate::ui::testing::input(egui::Vec2::new(800.0, 600.0), events),
            |ui| {
                answer = draw(ui.ctx(), &theme, &question);
            },
        );
        answer
    }

    fn key(key: Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn escape_cancels_and_enter_does_not_confirm_a_destructive_question() {
        assert_eq!(
            answer_with(vec![key(Key::Escape)]),
            Some(Answer::Cancel),
            "escape"
        );
        assert_eq!(answer_with(vec![key(Key::Enter)]), None, "enter");
        assert_eq!(answer_with(Vec::new()), None, "no key, no answer");
    }
}

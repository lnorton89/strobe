// ============================================================================
// Module:       strobe_app::ui::testing
// Description:  Test helper: one headless egui pass whose output is dropped
//               safely. Test code only.
//
// Dependencies: egui (headless context)
// ============================================================================

//! Running egui without a window.
//!
//! `Context::run_ui` returns a `FullOutput` whose texture deltas must be
//! applied or cleared, or dropping it panics (it is how egui catches an
//! integration that forgets to upload its font atlas). A test has nothing to
//! upload to, so every test pass goes through [`run`], which clears them and
//! hands back only what a test looks at. A test that paints the pass
//! ([`run_keeping`]) takes the deltas instead and applies them.

use egui::{Context, RawInput, Rect, TexturesDelta, Ui, Vec2, epaint::ClippedShape};

/// What one pass produced.
pub(super) struct Pass {
    /// The tessellation input, in paint order.
    pub(super) shapes: Vec<ClippedShape>,
    /// The AccessKit tree, when the context has AccessKit enabled.
    pub(super) accesskit: Option<egui::accesskit::TreeUpdate>,
}

/// An input for a screen of `size` with the window focused (unless an event
/// says it was lost). The modifiers
/// held are the last the events carry (a key or a click with Shift or Ctrl
/// on it), as a real window reports them beside the event: a
/// `ModifiersChanged` first, which every frame sets again, so nothing stays
/// held into a frame that has no such event.
pub(super) fn input(size: Vec2, mut events: Vec<egui::Event>) -> RawInput {
    let modifiers = events
        .iter()
        .rev()
        .find_map(|event| {
            if let egui::Event::Key { modifiers, .. }
            | egui::Event::PointerButton { modifiers, .. } = event
            {
                Some(*modifiers)
            } else {
                None
            }
        })
        .unwrap_or_default();
    events.insert(0, egui::Event::ModifiersChanged(modifiers));
    // A frame that carries the window losing focus is one the window does
    // not have focus in, as the platform layer reports it.
    let focused = !events
        .iter()
        .any(|event| matches!(event, egui::Event::WindowFocused(false)));
    RawInput {
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        focused,
        ..Default::default()
    }
}

/// Runs one pass of `add_contents` with `raw_input`.
pub(super) fn run(ctx: &Context, raw_input: RawInput, add_contents: impl FnMut(&mut Ui)) -> Pass {
    let mut textures = TexturesDelta::default();
    let pass = run_keeping(ctx, raw_input, add_contents, &mut textures);
    textures.clear();
    pass
}

/// [`run`], appending the pass's texture changes to `textures` (for a test
/// that paints the result) instead of dropping them.
pub(super) fn run_keeping(
    ctx: &Context,
    raw_input: RawInput,
    add_contents: impl FnMut(&mut Ui),
    textures: &mut TexturesDelta,
) -> Pass {
    let mut output = ctx.run_ui(raw_input, add_contents);
    textures.append(std::mem::take(&mut output.textures_delta));
    Pass {
        shapes: output.shapes,
        accesskit: output.platform_output.accesskit_update,
    }
}

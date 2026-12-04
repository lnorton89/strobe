// ============================================================================
// Module:       strobe_app::ui::icon
// Description:  Painting crate::icon's icons as Material Symbols glyphs with
//               egui, and the sizes the app draws an icon at.
//
// Dependencies: egui (Painter, Shape); crate::icon; super::m3.
//               Ported from rustaman's `gui::ui::icon` (D5, D130).
// ============================================================================

//! The icon set, painted.
//!
//! [`crate::icon`] owns the icon names and their meaning. This module draws
//! each one as a Material Symbols glyph (see `super::m3::symbol`), centred in
//! a rect and optionally rotated, in the theme's colour.

use crate::icon::Icon;
use egui::{Color32, Painter, Rect, Shape, Vec2};

/// Paints `icon` inside `rect`, in `color`. The icon is centred and drawn on
/// the largest square that fits, so a caller may hand over a non-square rect
/// without the shape distorting.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    paint_rotated(painter, rect, icon, color, 0.0);
}

/// [`paint`], turned `turns` of a full rotation clockwise about the icon's
/// centre. A disclosure chevron that *rotates* between closed and open reads
/// as the same object turning, where two chevrons swapped at the halfway
/// point read as one being replaced by another.
pub fn paint_rotated(painter: &Painter, rect: Rect, icon: Icon, color: Color32, turns: f32) {
    // The symbols' em box is the icon's optical box, so the glyph is set a
    // little larger than the icon's nominal square to read at the same weight.
    const OPTICAL: f32 = 1.2;
    let side = rect.width().min(rect.height());
    if side <= 0.0 {
        return;
    }
    let (_, glyph) = super::m3::symbol(icon);
    let font = egui::FontId::new(side * OPTICAL, super::m3::symbol_family());
    let galley = painter.layout_no_wrap(glyph.to_string(), font, color);
    let turns = if turns.is_finite() { turns } else { 0.0 };
    let angle = turns * std::f32::consts::TAU;
    let rotated = egui::emath::Rot2::from_angle(angle) * (galley.size() / 2.0);
    let pos = rect.center() - rotated;
    painter.add(Shape::Text(
        egui::epaint::TextShape::new(pos, galley, color).with_angle(angle),
    ));
}

/// Allocates a square of `size` in the current layout and paints `icon` into
/// it.
pub fn show(ui: &mut egui::Ui, icon: Icon, size: f32, color: Color32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    paint(ui.painter(), rect, icon, color);
    response
}

/// The size an icon is drawn at beside body text. Slightly smaller than the
/// text's own line height: an icon at the full line height optically
/// outweighs the label next to it.
pub const INLINE: f32 = 15.0;

/// The size for a primary destination: a rail entry.
pub const NAV: f32 = 20.0;

/// The size for a transport button's mark.
pub const TRANSPORT: f32 = 22.0;

/// The size for a disclosure arrow inside a dense row.
pub const DISCLOSURE: f32 = 12.0;

// The icon sizes have to keep their order, and these are relations between
// constants rather than facts about a running program.
const _: () = {
    assert!(
        NAV >= INLINE,
        "a nav icon smaller than an inline one inverts the hierarchy"
    );
    assert!(
        TRANSPORT >= NAV,
        "a transport mark is the largest icon on the surface"
    );
    assert!(
        DISCLOSURE < INLINE,
        "a disclosure arrow the size of an inline icon competes with the \
         row's own content"
    );
};

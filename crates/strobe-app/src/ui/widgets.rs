// ============================================================================
// Module:       strobe_app::ui::widgets
// Description:  The shared vocabulary every pane is built from: rail items,
//               tool and transport buttons, chips, banners, pane headers,
//               meters, empty states, and the hover ramp.
//
// Dependencies: egui; super::{theme, icon, motion}, crate::icon, crate::palette.
//               Ported and adapted from rustaman's `gui::ui::widgets` (D5, D130).
// ============================================================================

//! The widgets every pane shares.
//!
//! Building each pane out of raw `ui.label` and `ui.button` calls produces
//! an app where one pane's chips are two pixels taller than another's and
//! nobody can say why. Everything with a repeated shape is a function here.
//!
//! ## Every hover fades; nothing switches
//!
//! Hoverable surfaces route their highlight through [`hover_fill`], one
//! eased ramp over [`crate::motion::INSTANT`] for the whole window. One
//! control that snaps beside one that fades is most of what reads as
//! unfinished. (Under reduced motion the ramp has zero length.)
//!
//! ## Icons are geometry
//!
//! Nothing here sets an icon in a font; see [`crate::icon`].
//!
//! ## State is never colour alone
//!
//! A badge, chip or banner that carries a state always carries an icon and
//! a word as well as a colour (UI_DESIGN section 27).
//!
//! ## Measure, then allocate, then paint
//!
//! An `egui::Frame` does not wrap: it measures itself against the space left
//! on the current line and *then* allocates what it measured. Every
//! chip-shaped widget here therefore measures its text, allocates that size
//! exactly with [`egui::Ui::allocate_exact_size`], and paints into the rect
//! it gets back.

use super::icon as icons;
use super::motion;
use super::theme::{self, SELECTION_BAR, SPACE_MD, SPACE_SM, SPACE_XS};
use crate::color::Rgb;
use crate::icon::Icon;
use crate::palette::Palette;
use egui::{
    Align2, Color32, CornerRadius, FontId, Rect, Response, Sense, Stroke, StrokeKind, TextStyle,
    Ui, Vec2,
};
use std::sync::Arc;

/// How far a hover animation has progressed, 0..=1, eased.
#[must_use]
pub fn hover_t(ui: &Ui, id: egui::Id, hovered: bool) -> f32 {
    motion::hover(ui, id, hovered)
}

/// The fill for a hoverable surface, part-way through its ramp.
#[must_use]
pub fn hover_fill(ui: &Ui, id: egui::Id, hovered: bool, rest: Rgb, lifted: Rgb) -> Color32 {
    let t = hover_t(ui, id, hovered);
    theme::rgb(rest.lerp(lifted, t))
}

/// Where a selection bar sits, which follows from what it marks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bar {
    /// A list row, which runs from one edge of its pane to the other.
    Flush,
    /// A rounded card or rail entry: inset, because a square bar drawn
    /// flush inside a rounded card pokes its corners out through the card's.
    Inset,
}

/// The bar's corner radius in the [`Bar::Inset`] case.
const BAR_RADIUS: u8 = 2;

impl Bar {
    fn inset(self) -> f32 {
        match self {
            Self::Flush => 0.0,
            Self::Inset => SPACE_XS,
        }
    }

    fn radius(self) -> CornerRadius {
        match self {
            Self::Flush => CornerRadius::ZERO,
            Self::Inset => CornerRadius::same(BAR_RADIUS),
        }
    }
}

/// Paints the bar down the leading edge of a selected row or card. Every
/// selection marker in the app comes through here. It grows out from the
/// centre rather than appearing whole, so moving a selection down a list
/// reads as one marker travelling. **Key `id` on the thing selected**, not
/// on its position.
pub fn accent_bar(
    ui: &Ui,
    painter: &egui::Painter,
    id: egui::Id,
    rect: Rect,
    bar: Bar,
    color: Rgb,
) {
    let grown = motion::toggle(ui.ctx(), id.with("selected"), true, motion::QUICK);
    let height = (rect.height() - bar.inset() * 2.0).max(0.0) * grown;
    let painted = Rect::from_center_size(
        egui::pos2(rect.left() + SELECTION_BAR / 2.0, rect.center().y),
        Vec2::new(SELECTION_BAR, height),
    );
    painter.rect_filled(painted, bar.radius(), theme::rgb(color));
}

/// The fill behind a selectable row or card.
#[must_use]
pub fn selection_fill(
    ui: &Ui,
    theme: &Palette,
    id: egui::Id,
    selected: bool,
    hovered: bool,
    rest: Rgb,
) -> Color32 {
    if selected {
        theme::rgb(theme.selection)
    } else {
        hover_fill(ui, id, hovered, rest, theme.hover)
    }
}

/// The width of the keyboard-focus ring (D243).
pub const FOCUS_RING: f32 = 2.0;

/// Tells AccessKit what `response` is (its role, its name and, for a toggle
/// or a selectable item, whether it is on) and paints the keyboard-focus
/// ring inside its rect while it has focus (D243, D715). Every widget Strobe
/// paints itself calls this once it has its response; the library's widgets
/// do the same for themselves. `selected` is `None` for a plain button.
///
/// The ring is drawn inside the rect, so a widget against a pane's edge
/// keeps all of it where a clip would cut an outside one.
pub fn accessible(
    ui: &Ui,
    response: &Response,
    role: egui::Role,
    name: &str,
    selected: Option<bool>,
    radius: CornerRadius,
) {
    describe(response, role, ui.is_enabled(), name, selected);
    focus_ring(ui, response, radius);
}

/// Tells AccessKit and egui's output events what `response` is.
///
/// `egui_material3::a11y::describe`, without its copy of `name` on every
/// frame: egui asks for the description only when an event fires or
/// AccessKit is on, so the name is borrowed until then (D800).
pub fn describe(
    response: &Response,
    role: egui::Role,
    enabled: bool,
    name: &str,
    selected: Option<bool>,
) {
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(role, enabled, name);
        info.selected = selected;
        info
    });
}

/// [`describe`] with the name made by `name`, only when egui asks for it.
pub fn describe_with(
    response: &Response,
    role: egui::Role,
    enabled: bool,
    name: impl Fn() -> String,
    selected: Option<bool>,
) {
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(role, enabled, name());
        info.selected = selected;
        info
    });
}

/// `egui_material3::a11y::slider`, borrowing `name` as [`describe`] does.
pub fn describe_slider(response: &Response, enabled: bool, name: &str, value: f64) {
    response.widget_info(|| egui::WidgetInfo::slider(enabled, value, name));
}

/// Names the input control `id` for a screen reader. The library's text
/// fields give UI Automation a placeholder at most and its number fields
/// nothing, which leaves Name empty. The string is made only while AccessKit
/// is on, so `format_args!` costs nothing otherwise.
pub fn name_control(ui: &Ui, id: egui::Id, name: impl std::fmt::Display) {
    ui.ctx()
        .accesskit_node_builder(id, |node| node.set_label(name.to_string()));
}

/// Names `response` "`what` `card`" for a screen reader, so a library
/// card's "More" and "Favourite" say which scene they act on (U-10, D999).
/// The string is made only while AccessKit is on.
pub fn name_by_card(ui: &Ui, response: &Response, what: &str, card: &str) {
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_label(format!("{what} {card}"));
    });
}

/// What a screen reader asked of a value bar this frame: a value to set,
/// or one step up or down (U-10, D999).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BarRequest {
    /// `SetValue`: go to this value.
    Set(f64),
    /// `Increment`.
    Up,
    /// `Decrement`.
    Down,
}

/// The last AccessKit request aimed at the value bar `id`, if any. Empty
/// unless a screen reader is acting, so a frame without one only walks an
/// empty event list.
pub fn bar_request(ui: &Ui, id: egui::Id) -> Option<BarRequest> {
    use egui::accesskit::{Action, ActionData};
    ui.input(|input| {
        input.events.iter().rev().find_map(|event| {
            let egui::Event::AccessKitActionRequest(request) = event else {
                return None;
            };
            if request.target_node != id.accesskit_id()
                || request.target_tree != egui::accesskit::TreeId::ROOT
            {
                return None;
            }
            match request.action {
                Action::SetValue => match request.data {
                    Some(ActionData::NumericValue(value)) => Some(BarRequest::Set(value)),
                    Some(_) | None => None,
                },
                Action::Increment => Some(BarRequest::Up),
                Action::Decrement => Some(BarRequest::Down),
                Action::Click
                | Action::Focus
                | Action::Blur
                | Action::Collapse
                | Action::Expand
                | Action::CustomAction
                | Action::HideTooltip
                | Action::ShowTooltip
                | Action::ReplaceSelectedText
                | Action::ScrollDown
                | Action::ScrollLeft
                | Action::ScrollRight
                | Action::ScrollUp
                | Action::ScrollIntoView
                | Action::ScrollToPoint
                | Action::SetScrollOffset
                | Action::SetTextSelection
                | Action::SetSequentialFocusNavigationStartingPoint
                | Action::ShowContextMenu => None,
            }
        })
    })
}

/// Tells a screen reader a value bar's extent and what it may ask of it,
/// so a client can set a value or step it. Runs only while one is on.
pub fn declare_bar(ui: &Ui, id: egui::Id, (min, max): (f64, f64), step: f64) {
    ui.ctx().accesskit_node_builder(id, |node| {
        use egui::accesskit::Action;
        node.set_min_numeric_value(min);
        node.set_max_numeric_value(max);
        node.set_numeric_value_step(step);
        node.add_action(Action::SetValue);
        node.add_action(Action::Increment);
        node.add_action(Action::Decrement);
    });
}

/// Scrolls `response` into view the frame it gains keyboard focus. egui
/// moves focus on Tab but leaves the scroll where it was, so a stop below a
/// scroll area's edge would hold the keyboard out of sight (U-10). Called
/// inside the scroll area's pass, which is when egui takes the request.
pub fn keep_in_view(response: &Response) {
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
}

/// [`keep_in_view`], passing the response on: for wrapping a library
/// widget's `ui.add`.
#[must_use]
pub fn in_view(response: Response) -> Response {
    keep_in_view(&response);
    response
}

/// The keyboard-focus ring around `response` while it has focus: 2 px of
/// the accent, which clears 3:1 against every surface in every theme
/// (`the_focus_ring_stands_out_from_every_surface_it_can_sit_on`).
pub fn focus_ring(ui: &Ui, response: &Response, radius: CornerRadius) {
    keep_in_view(response);
    if response.has_focus() {
        // A painter of its own, at full opacity: a control dimmed until the
        // pointer comes near (a group header's actions) still shows where
        // the keyboard is.
        egui::Painter::new(ui.ctx().clone(), ui.layer_id(), ui.clip_rect()).rect_stroke(
            response.rect,
            radius,
            Stroke::new(FOCUS_RING, theme::rgb(theme::palette().accent)),
            StrokeKind::Inside,
        );
    }
}

/// The height of a [`nav_item`], with or without its label.
pub fn nav_item_height(show_label: bool) -> f32 {
    if show_label { 50.0 } else { 38.0 }
}

/// A navigation-rail entry: an icon over a short label, and an accent bar
/// when active. A disabled entry (a workspace that is not built yet) is
/// drawn faint and says why in its tooltip. With `show_label` false only the
/// icon remains (a narrow window).
pub fn nav_item(
    ui: &mut Ui,
    theme: &Palette,
    icon: Icon,
    label: &str,
    active: bool,
    enabled: bool,
    show_label: bool,
) -> Response {
    nav_item_sized(
        ui,
        theme,
        icon,
        label,
        active,
        enabled,
        show_label,
        nav_item_height(show_label),
    )
}

/// The height of an icon-only [`nav_item`] in a window too short for the
/// usual one: the indicator pill's own height, so nothing is cut.
pub const NAV_ITEM_COMPACT: f32 = 32.0;

/// [`nav_item`] at a given `height` (a rail that must fit a short window).
#[expect(
    clippy::too_many_arguments,
    reason = "nav_item's arguments and the height it was given"
)]
pub fn nav_item_sized(
    ui: &mut Ui,
    theme: &Palette,
    icon: Icon,
    label: &str,
    active: bool,
    enabled: bool,
    show_label: bool,
    height: f32,
) -> Response {
    let width = ui.available_width();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), sense);
    let painter = ui.painter();

    // The M3 navigation-rail item: a 56x32 pill in the secondary
    // container colour behind the icon marks the destination (it grows out
    // from the centre), the hover state layer sits on the same pill, and
    // the label sits under it. No accent bar.
    const INDICATOR: Vec2 = Vec2::new(56.0, 32.0);
    let icon_centre = if show_label {
        egui::pos2(rect.center().x, rect.top() + 18.0)
    } else {
        rect.center()
    };
    let grown = motion::toggle(ui.ctx(), response.id.with("active"), active, motion::QUICK);
    let hovered = hover_t(ui, response.id, enabled && response.hovered());
    let pill = Rect::from_center_size(
        icon_centre,
        Vec2::new(INDICATOR.x * grown.max(0.5), INDICATOR.y),
    );
    let pill_radius = CornerRadius::same((INDICATOR.y / 2.0) as u8);
    if grown > 0.0 {
        painter.rect_filled(
            pill,
            pill_radius,
            theme::rgb(theme.app.lerp(theme.selection, grown)),
        );
    }
    if hovered > 0.0 {
        painter.rect_filled(
            Rect::from_center_size(icon_centre, INDICATOR),
            pill_radius,
            theme::translucent(theme.text, (hovered * 0.08 * 255.0) as u8),
        );
    }
    let colour = if !enabled {
        theme.text_faint
    } else if active {
        theme.selection_text
    } else {
        theme.text_muted
    };
    icons::paint(
        painter,
        Rect::from_center_size(icon_centre, Vec2::splat(icons::NAV)),
        icon,
        theme::rgb(colour),
    );
    if show_label {
        painter.text(
            egui::pos2(rect.center().x, rect.bottom() - 9.0),
            Align2::CENTER_CENTER,
            label,
            FontId::new(11.0, egui::FontFamily::Proportional),
            theme::rgb(if active { theme.text } else { colour }),
        );
    }
    accessible(
        ui,
        &response,
        egui::Role::Tab,
        label,
        Some(active),
        CornerRadius::same(theme::radius()),
    );
    response
}

/// A borderless square icon button, for the title bar and toolbars.
pub fn icon_button(ui: &mut Ui, theme: &Palette, icon: Icon, tooltip: &str) -> Response {
    let _ = theme; // Colours reach the widget through the M3 theme (D710).
    let response = ui.add(
        egui_material3::MaterialIconButton::standard(super::m3::symbol(icon).1)
            .size(egui_material3::IconButtonSize::ExtraSmall)
            .min_touch_target(false)
            .label(tooltip),
    );
    keep_in_view(&response);
    super::help::hovered(response, tooltip)
}

/// A window-control button for the custom title bar. The close variant
/// highlights in the danger colour, as every Windows window does.
pub fn window_button(
    ui: &mut Ui,
    theme: &Palette,
    icon: Icon,
    tooltip: &str,
    closes: bool,
) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(40.0, theme::TITLE_BAR_HEIGHT), Sense::click());
    let lifted = if closes { theme.danger } else { theme.hover };
    let fill = hover_fill(ui, response.id, response.hovered(), theme.app, lifted);
    ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
    // The mark flips to the on-accent colour as the danger fill comes up, or
    // it goes unreadable against it at the end of the ramp.
    let t = hover_t(ui, response.id, response.hovered());
    let mark = if closes {
        theme.text.lerp(theme.text_on_accent, t)
    } else {
        theme.text
    };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(icons::INLINE)),
        icon,
        theme::rgb(mark),
    );
    accessible(
        ui,
        &response,
        egui::Role::Button,
        tooltip,
        None,
        CornerRadius::ZERO,
    );
    super::help::hovered(response, tooltip)
}

/// A small tool button: an icon and a label, tinted when `active`.
pub fn tool_button(
    ui: &mut Ui,
    theme: &Palette,
    icon: Icon,
    label: &str,
    active: bool,
    tooltip: &str,
) -> Response {
    tool_button_fitted(ui, theme, icon, label, active, tooltip, true)
}

/// [`tool_button`], with its label left out when `labelled` is false: the
/// icon alone, and the label moved into the tooltip. For a toolbar too
/// narrow for its words (U-09).
pub fn tool_button_fitted(
    ui: &mut Ui,
    theme: &Palette,
    icon: Icon,
    label: &str,
    active: bool,
    tooltip: &str,
    labelled: bool,
) -> Response {
    let _ = theme; // Colours reach the widget through the M3 theme (D710).
    let (name, glyph) = super::m3::symbol(icon);
    let response = if labelled {
        let button = if active {
            egui_material3::MaterialButton::filled_tonal(label)
        } else {
            egui_material3::MaterialButton::outlined(label)
        };
        ui.add(
            button
                .size(egui_material3::ButtonSize::ExtraSmall)
                .leading_icon(name)
                .selected(active),
        )
    } else {
        let button = if active {
            egui_material3::MaterialIconButton::filled_tonal(glyph)
        } else {
            egui_material3::MaterialIconButton::outlined(glyph)
        };
        ui.add(
            button
                .size(egui_material3::IconButtonSize::ExtraSmall)
                .min_touch_target(false)
                .label(label),
        )
    };
    keep_in_view(&response);
    // An icon alone has no words, so its tooltip starts with its name. A
    // caller that gave the same sentence as both (the direction and star
    // buttons) would read it twice.
    if labelled || !response.hovered() || label == tooltip {
        super::help::hovered(response, tooltip)
    } else {
        super::help::hovered(response, &format!("{label}. {tooltip}"))
    }
}

/// How a transport button is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    /// Ready to press.
    Normal,
    /// Latched on (a held cue).
    Active,
    /// Not wired to anything yet; drawn faint, with a dashed outline so it
    /// reads as absent rather than merely quiet.
    Unavailable,
}

/// A transport button: a large square with a mark in it.
pub fn transport_button(
    ui: &mut Ui,
    theme: &Palette,
    icon: Icon,
    look: Look,
    tooltip: &str,
) -> Response {
    let _ = theme; // Colours reach the widget through the M3 theme (D710).
    let glyph = super::m3::symbol(icon).1;
    let button = match look {
        Look::Normal => egui_material3::MaterialIconButton::filled_tonal(glyph),
        Look::Active => egui_material3::MaterialIconButton::filled(glyph),
        Look::Unavailable => egui_material3::MaterialIconButton::standard(glyph).enabled(false),
    };
    let response = ui.add(
        button
            .size(theme::TRANSPORT_BUTTON)
            .min_touch_target(false)
            .label(tooltip),
    );
    keep_in_view(&response);
    super::help::hovered(response, tooltip)
}

/// The blackout button: a distinct danger-outlined control that fills when
/// the output is blacked out, and says so in words.
pub fn blackout_button(ui: &mut Ui, theme: &Palette, on: bool, tooltip: &str) -> Response {
    let label = if on { "BLACKOUT ON" } else { "BLACKOUT" };
    let font = FontId::new(13.0, egui::FontFamily::Proportional);
    let colour = if on {
        theme.text_on_accent
    } else {
        theme.danger
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, theme::rgb(colour));
    let width = SPACE_MD + icons::INLINE + SPACE_XS + galley.size().x + SPACE_MD;
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, theme::TRANSPORT_BUTTON), Sense::click());
    let rest = if on { theme.danger } else { theme.panel };
    let lifted = if on { theme.danger } else { theme.raised };
    let fill = hover_fill(ui, response.id, response.hovered(), rest, lifted);
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(theme::radius()), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(theme::radius()),
        Stroke::new(if on { 2.0 } else { 1.5 }, theme::rgb(theme.danger)),
        StrokeKind::Inside,
    );
    icons::paint(
        painter,
        Rect::from_center_size(
            egui::pos2(
                rect.left() + SPACE_MD + icons::INLINE / 2.0,
                rect.center().y,
            ),
            Vec2::splat(icons::INLINE),
        ),
        Icon::Blackout,
        theme::rgb(colour),
    );
    painter.galley(
        egui::pos2(
            rect.left() + SPACE_MD + icons::INLINE + SPACE_XS,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        theme::rgb(colour),
    );
    accessible(
        ui,
        &response,
        egui::Role::Button,
        "Blackout",
        Some(on),
        CornerRadius::same(theme::radius()),
    );
    super::help::hovered(response, tooltip)
}

/// A primary (accent-filled) button.
pub fn primary_button(ui: &mut Ui, theme: &Palette, label: &str) -> Response {
    let _ = theme; // Colours reach the widget through the M3 theme (D710).
    in_view(ui.add(
        egui_material3::MaterialButton::filled(label).size(egui_material3::ButtonSize::ExtraSmall),
    ))
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The Browse button beside a path field (D470): disabled while a dialog
/// is already open. Returns whether it was clicked.
pub fn browse_button(ui: &mut Ui, theme: &Palette, picking: bool) -> bool {
    ui.add_enabled_ui(!picking, |ui| {
        button(ui, theme, Some(Icon::Folder), "Browse...")
            .on_hover_text("Choose it in the system's dialog")
            .on_disabled_hover_text("A file dialog is already open")
    })
    .inner
    .clicked()
}

/// The height of a [`button`].
pub const BUTTON_HEIGHT: f32 = 26.0;

/// A secondary button: raised surface, outlined, an optional leading icon.
pub fn button(ui: &mut Ui, theme: &Palette, icon: Option<Icon>, label: &str) -> Response {
    let _ = theme; // Colours reach the widget through the M3 theme (D710).
    let mut button = egui_material3::MaterialButton::outlined(label)
        .size(egui_material3::ButtonSize::ExtraSmall);
    if let Some(icon) = icon {
        button = button.leading_icon(super::m3::symbol(icon).0);
    }
    in_view(ui.add(button)).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A text button (M3's lowest-emphasis button): a label, an optional
/// leading icon, no container until hovered. For the third action in a row
/// and actions inside dense rows.
pub fn text_button(ui: &mut Ui, icon: Option<Icon>, label: &str) -> Response {
    let mut button = egui_material3::MaterialButton::text(label);
    if let Some(icon) = icon {
        button = button.leading_icon(super::m3::symbol(icon).0);
    }
    in_view(ui.add(button)).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Whether the popup egui keeps for `response` is open.
fn popup_open(response: &Response) -> bool {
    egui::Popup::is_id_open(&response.ctx, egui::Popup::default_response_id(response))
}

/// `response.context_menu(add)`, built only on the frames it can show:
/// the one it is opened (a secondary click) and those it is open. egui
/// builds the popup, its style on the heap among it, on every frame it is
/// asked, open or not, and every row and card asks (D800).
///
/// The Menu key, or Shift+F10, opens it too while `response` or a widget
/// drawn on it has the keyboard (D1224).
pub fn context_menu(response: &Response, add: impl FnOnce(&mut Ui)) {
    menu_on(response, response.interact_rect, false, add);
}

/// [`context_menu`] for a row with other widgets on it or beside it: the
/// keyboard may be on any of them, and a right click on any of them is one on
/// the row. `area` holds them all, as far as they are in sight.
pub fn context_menu_over(response: &Response, area: Rect, add: impl FnOnce(&mut Ui)) {
    let ctx = &response.ctx;
    let on = ctx
        .input(|input| {
            let pointer = &input.pointer;
            pointer
                .secondary_clicked()
                .then(|| pointer.interact_pos())
                .flatten()
        })
        .is_some_and(|at| area.contains(at) && ctx.layer_id_at(at) == Some(response.layer_id));
    menu_on(response, area, on, add);
}

/// The widest a menu is, in points: M3's. Its lines take all the width they
/// are offered, which was 600 and covered the controls being set (D1225).
const MENU_WIDTH: f32 = 280.0;

/// `add` in a menu no wider than [`MENU_WIDTH`].
fn narrow(add: impl FnOnce(&mut Ui)) -> impl FnOnce(&mut Ui) {
    |ui| {
        ui.set_max_width(MENU_WIDTH);
        add(ui);
    }
}

/// The menu of `response`, whose keyboard stops are in `area`; `on` says a
/// right click was on one of them.
fn menu_on(response: &Response, area: Rect, on: bool, add: impl FnOnce(&mut Ui)) {
    let add = narrow(add);
    let ctx = &response.ctx;
    let id = egui::Popup::default_response_id(response);
    // Where the keyboard was when a key opened the menu, to give it back.
    let from_id = id.with("opened-from");
    if response.secondary_clicked() || on {
        ctx.data_mut(|data| data.remove::<egui::Id>(from_id));
        // `Response::context_menu`, opened by the click on `on` as well.
        egui::Popup::context_menu(response)
            .open_memory(Some(egui::SetOpenCommand::Bool(true)))
            .show(add);
        return;
    }
    if menu_key(ctx)
        && let Some(focused) = focused_in(response, area)
    {
        // A row can have the keyboard and be scrolled out of sight; its menu
        // would lie on another row and read as that one's (D1224).
        response.scroll_to_me(None);
        egui::Popup::open_id(ctx, id);
        ctx.data_mut(|data| {
            data.insert_temp(from_id, focused);
            data.insert_temp(first_item_id(), true);
        });
    }
    if !egui::Popup::is_id_open(ctx, id) {
        return;
    }
    let from = ctx.data(|data| data.get_temp::<egui::Id>(from_id));
    let Some(from) = from else {
        response.context_menu(add);
        return;
    };
    // Under the row, not at a pointer that may be anywhere.
    egui::Popup::context_menu(response)
        .anchor(response.rect)
        .show(add);
    if !egui::Popup::is_id_open(ctx, id) {
        ctx.data_mut(|data| data.remove::<egui::Id>(from_id));
        ctx.memory_mut(|memory| memory.request_focus(from));
    }
}

/// Whether the key that asks for a context menu was pressed this frame.
fn menu_key(ctx: &egui::Context) -> bool {
    ctx.input(|input| {
        input.key_pressed(egui::Key::Menu)
            || (input.modifiers.shift && input.key_pressed(egui::Key::F10))
    })
}

/// The widget with the keyboard, if it is `response` or drawn on `area` in
/// the same layer.
fn focused_in(response: &Response, area: Rect) -> Option<egui::Id> {
    let focused = response.ctx.memory(|memory| memory.focused())?;
    if focused == response.id {
        return Some(focused);
    }
    let there = response.ctx.read_response(focused)?;
    (there.layer_id == response.layer_id && area.expand(1.0).contains_rect(there.interact_rect))
        .then_some(focused)
}

/// Set while a menu a key has just opened waits to give its first item the
/// keyboard.
fn first_item_id() -> egui::Id {
    egui::Id::unique("menu-first-item")
}

/// Whether the menu being drawn was opened from the keyboard, so that what
/// it opens should take the keyboard too.
pub fn menu_by_key(response: &Response) -> bool {
    let id = egui::Popup::default_response_id(response).with("opened-from");
    response
        .ctx
        .data(|data| data.get_temp::<egui::Id>(id))
        .is_some()
}

/// `egui::Popup::menu(button).show(add)`, built only on the frames it can
/// show: the one the button toggles it and those it is open (D800).
pub fn button_menu(button: &Response, add: impl FnOnce(&mut Ui)) {
    if button.clicked() || popup_open(button) {
        egui::Popup::menu(button).show(narrow(add));
    }
}

/// [`button_menu`] for controls that are used more than once: a click inside
/// leaves it open, and one outside, or Esc, closes it (D1364).
pub fn button_panel(button: &Response, add: impl FnOnce(&mut Ui)) {
    if button.clicked() || popup_open(button) {
        egui::Popup::menu(button)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(narrow(add));
    }
}

/// A rail entry with its word beside the icon, in the open rail (D1367). The
/// icon is where the rail of icons has it.
pub fn nav_item_wide(
    ui: &mut Ui,
    theme: &Palette,
    icon: Icon,
    label: &str,
    active: bool,
    height: f32,
) -> Response {
    /// Half the width of the rail's icon column inside its margins.
    const ICON_X: f32 = theme::RAIL_WIDTH_ICONS / 2.0 - SPACE_XS;
    /// The pill's height, as [`nav_item_sized`] draws it.
    const PILL: f32 = 32.0;
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    let hovered = hover_t(ui, response.id, response.hovered());
    let pill = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), PILL.min(height)));
    let radius = CornerRadius::same((PILL / 2.0) as u8);
    let painter = ui.painter();
    if active {
        painter.rect_filled(pill, radius, theme::rgb(theme.selection));
    }
    if hovered > 0.0 {
        let wash = theme::translucent(theme.text, (hovered * 0.08 * 255.0) as u8);
        painter.rect_filled(pill, radius, wash);
    }
    let ink = if active {
        theme.selection_text
    } else {
        theme.text_muted
    };
    let centre = egui::pos2(rect.left() + ICON_X, rect.center().y);
    icons::paint(
        painter,
        Rect::from_center_size(centre, Vec2::splat(icons::NAV)),
        icon,
        theme::rgb(ink),
    );
    let left = centre.x + icons::NAV / 2.0 + SPACE_MD;
    let font = egui::TextStyle::Body.resolve(ui.style());
    let words = truncated(ui, label, font, theme.text, (rect.right() - left).max(0.0));
    ui.painter().galley(
        egui::pos2(left, rect.center().y - words.size().y / 2.0),
        words,
        theme::rgb(theme.text),
    );
    accessible(ui, &response, egui::Role::Tab, label, Some(active), radius);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// An entry in a context menu or popup menu: M3's menu item, the menu's full
/// width, faint and unclickable when `enabled` is false. It does not close
/// the menu: the caller calls `ui.close()` when it acts.
pub fn menu_item(ui: &mut Ui, icon: Option<Icon>, label: &str, enabled: bool) -> Response {
    let mut item = egui_material3::MaterialMenuItem::new(label).enabled(enabled);
    if let Some(icon) = icon {
        item = item.leading_icon(super::m3::symbol(icon).0);
    }
    let response = ui.add(item);
    if enabled
        && ui
            .ctx()
            .data(|data| data.get_temp::<bool>(first_item_id()))
            .is_some()
    {
        ui.ctx()
            .data_mut(|data| data.remove::<bool>(first_item_id()));
        response.request_focus();
    }
    response
}

/// A dropdown (M3's outlined select) choosing `current` from `options`,
/// each a value and its label, `width` wide. The response is marked
/// changed when the choice changed. `id` keeps two selects apart. `name` is
/// what a screen reader calls it: its row's title (D861). A value not among
/// the options shows as none chosen.
pub fn select<T: PartialEq + Clone>(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    name: &str,
    current: &mut T,
    options: &[(T, &str)],
    width: f32,
) -> Response {
    select_with_placeholder(ui, id, name, current, options, width, "")
}

/// [`select`] that shows `placeholder` while `current` is none of the
/// options (a monitor not chosen yet), rather than the library's generic
/// "Select an option".
pub fn select_with_placeholder<T: PartialEq + Clone>(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    name: &str,
    current: &mut T,
    options: &[(T, &str)],
    width: f32,
    placeholder: &str,
) -> Response {
    // Outlined like the text fields beside it in a row (UI_REVIEW grammar):
    // one border shape for every box that takes a value.
    let mut select = egui_material3::MaterialSelect::for_value(current)
        .variant(egui_material3::SelectVariant::Outlined)
        .id_salt(id)
        .width(width)
        .options(options.iter().map(|(value, label)| (value.clone(), *label)));
    if !placeholder.is_empty() {
        select = select.placeholder(placeholder);
    }
    // The theme turns on the library's focus ring for fields (D830), so a
    // focused select is ringed as every other control is (D243, D715).
    let response = in_view(ui.add(select));
    // The library names a select by its placeholder ("Select an option",
    // "Not chosen"), which says nothing of what it sets. Name it by its
    // row's title instead (D861). Only built when a screen reader is on.
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_label(name);
    });
    response
}

/// Whether a [`select`]'s list is open, as the library keeps it between
/// frames: the id of the open select under a fixed key in the context's
/// temporary data. Read before the frame draws, so an Esc that is about to
/// close the list is seen to belong to it (D1090). The key is the library's
/// (`egui_material3::open_select`), so a test pins it.
pub fn select_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<egui::Id>(egui::Id::unique("egui_material3::open_select")))
        .is_some()
}

/// One cell of a [`segmented`] switch: its icon, its label and its
/// tooltip.
pub type Segment<'a> = (Icon, &'a str, &'a str);

/// A segmented switch (D291): `segments` side by side in one outlined
/// track, `cell` wide each, the `active` one filled with the accent. A cell
/// too narrow for its label shows its icon alone (the label is in the
/// tooltip and the help bar either way). Returns the cell clicked this
/// frame. `id` keeps two switches apart.
pub fn segmented(
    ui: &mut Ui,
    theme: &Palette,
    id: &str,
    segments: &[Segment<'_>],
    active: usize,
    cell: f32,
) -> Option<usize> {
    let _ = theme; // Colours reach the widget through the M3 theme (D710).
    let mut selected = active;
    let mut group = egui_material3::SegmentedButton::single(&mut selected)
        .id_salt(id)
        .show_check(false);
    for (icon, label, tooltip) in segments {
        let fits = cell >= 96.0;
        let segment = if fits {
            egui_material3::Segment::new(*label).icon(super::m3::symbol(*icon).0)
        } else {
            egui_material3::Segment::icon_only(super::m3::symbol(*icon).0, *label)
        };
        group = group.segment(segment.hover_text(*tooltip));
    }
    let response = group.show(ui);
    (response.response.changed() && selected != active).then_some(selected)
}

/// A key, drawn as a key cap: outlined, in the monospace face, in `colour`.
/// A shortcut in Settings, a macro's key in Mappings.
pub fn keycap(ui: &mut Ui, theme: &Palette, text: &str, colour: Rgb) -> Response {
    egui::Frame::new()
        .fill(theme::rgb(theme.app))
        .stroke(Stroke::new(1.0, theme::rgb(theme.border_strong)))
        .corner_radius(CornerRadius::same(theme::radius()))
        .inner_margin(theme::margin_xy(SPACE_SM, SPACE_XS / 2.0))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .monospace()
                    .color(theme::rgb(colour)),
            );
        })
        .response
}

/// How strongly a status colour tints its chip: a wash behind text drawn in
/// the same hue at full strength.
const STATUS_TINT: u8 = 38;

/// Draws an M3 chip that shows information and is not a button (D830), its
/// label in the small face: a filled `fill` pill, or a status wash.
fn display_chip(ui: &mut Ui, chip: egui_material3::MaterialChip<'_>) -> Response {
    ui.scope(|ui| {
        super::cache::small_text(ui);
        ui.add(chip)
    })
    .inner
}

/// The chip [`status_chip`] draws.
fn status_material_chip(
    icon: Icon,
    text: &str,
    color: Rgb,
) -> egui_material3::MaterialChip<'static> {
    egui_material3::MaterialChip::assist(text)
        .leading_icon(super::m3::symbol(icon).0)
        .container_color(theme::translucent(color, STATUS_TINT))
        .content_color(theme::rgb(color))
        .display_only(true)
}

/// A small labelled pill: a count, a source badge. An M3 chip that shows
/// information (D830), filled with `fill`.
pub fn chip(ui: &mut Ui, text: &str, fill: Rgb, text_color: Rgb) -> Response {
    display_chip(
        ui,
        egui_material3::MaterialChip::assist(text)
            .container_color(theme::rgb(fill))
            .content_color(theme::rgb(text_color))
            .display_only(true),
    )
}

/// A chip carrying a **status**: an icon, a word, and the status colour as a
/// wash behind them. An M3 chip that shows information (D830).
pub fn status_chip(ui: &mut Ui, icon: Icon, text: &str, color: Rgb) -> Response {
    display_chip(ui, status_material_chip(icon, text, color))
}

/// The width [`status_chip`] takes for `text`, so a row can leave out a chip
/// that has no room rather than draw it under its neighbours.
#[must_use]
pub fn status_chip_width(ui: &mut Ui, text: &str) -> f32 {
    let saved = Arc::clone(ui.style());
    super::cache::small_text(ui);
    let width = status_material_chip(Icon::Info, text, Rgb::new(0, 0, 0))
        .desired_size(ui)
        .x;
    ui.set_style(saved);
    width
}

/// [`status_chip`] for a chip that sits over a picture: `plate` is the
/// colour of an opaque-ish backing that keeps the words readable whatever
/// the picture is doing.
pub fn status_chip_over(
    ui: &mut Ui,
    icon: Icon,
    text: &str,
    color: Rgb,
    plate: Option<Rgb>,
) -> Response {
    chip_over(ui, icon, text, color, plate, Sense::hover())
}

/// [`status_chip_over`] that can be clicked: the same pill, so a button
/// beside a status chip over a picture matches it in height and fill and
/// reads on any picture (a bare outlined button washed out on a bright one).
pub fn chip_button_over(ui: &mut Ui, icon: Icon, text: &str, color: Rgb, plate: Rgb) -> Response {
    let response = chip_over(ui, icon, text, color, Some(plate), Sense::click());
    focus_ring(ui, &response, CornerRadius::same(theme::radius()));
    in_view(response).on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn chip_over(
    ui: &mut Ui,
    icon: Icon,
    text: &str,
    color: Rgb,
    plate: Option<Rgb>,
    sense: Sense,
) -> Response {
    /// How strongly the status colour tints the pill: a wash behind text
    /// drawn in the same hue at full strength.
    const TINT: u8 = 38;
    let font = TextStyle::Small.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, theme::rgb(color));
    let glyph = icons::DISCLOSURE;
    let size = Vec2::new(
        galley.size().x + glyph + SPACE_XS + SPACE_SM * 2.0,
        galley.size().y + SPACE_XS * 1.5,
    );
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let painter = ui.painter();
    if let Some(plate) = plate {
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::radius()),
            theme::translucent(plate, 224),
        );
    }
    let tint = if sense.senses_click() && response.hovered() {
        TINT * 2
    } else {
        TINT
    };
    painter.rect_filled(
        rect,
        CornerRadius::same(theme::radius()),
        theme::translucent(color, tint),
    );
    icons::paint(
        painter,
        Rect::from_center_size(
            egui::pos2(rect.left() + SPACE_SM + glyph / 2.0, rect.center().y),
            Vec2::splat(glyph),
        ),
        icon,
        theme::rgb(color),
    );
    painter.galley(
        egui::pos2(
            rect.left() + SPACE_SM + glyph + SPACE_XS,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        theme::rgb(color),
    );
    response
}

/// Lays a single line of text out, truncated with an ellipsis if it does not
/// fit `width`: after the last whole word that fits, when that keeps at
/// least half the line ("Original Strobe…", not "Original Str…"), and
/// mid-word otherwise (a name with no spaces, or one long word).
pub fn truncated(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Rgb,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let width = width.max(0.0);
    let layout = |text: String, wrap: bool| {
        let mut job = egui::text::LayoutJob::single_section(
            text,
            egui::TextFormat::simple(font.clone(), theme::rgb(color)),
        );
        if wrap {
            job.wrap = egui::text::TextWrapping::truncate_at_width(width);
        }
        ui.painter().layout_job(job)
    };
    let galley = layout(text.to_string(), true);
    if !galley.elided {
        return galley;
    }
    let mut best = None;
    for (at, _) in text.match_indices(' ') {
        let words = text.get(..at).unwrap_or_default().trim_end();
        if words.is_empty() {
            continue;
        }
        let candidate = layout(format!("{words}\u{2026}"), false);
        if candidate.size().x > width {
            break;
        }
        best = Some(candidate);
    }
    match best {
        Some(words) if words.size().x >= width * 0.5 => words,
        Some(_) | None => galley,
    }
}

/// A scene's identity colour: stable for a name, whatever its position in
/// the list, so a scene keeps one swatch in the browser and on the cue
/// strip (UI_DESIGN section 19). FNV-1a of the name into the theme's ramp.
#[must_use]
pub fn scene_colour(theme: &Palette, name: &str) -> Rgb {
    theme.series_for(name_hash(name))
}

/// A scene's two cover colours (D474): its identity colour and a second
/// one from the same ramp, also stable for the name, for the generated
/// picture of a scene that has none.
#[must_use]
pub fn scene_colours(theme: &Palette, name: &str) -> (Rgb, Rgb) {
    let hash = name_hash(name);
    (
        theme.series_for(hash),
        theme.series_for(hash.rotate_left(23) ^ 0x9e37_79b9_7f4a_7c15),
    )
}

/// FNV-1a of `name`.
fn name_hash(name: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in name.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// A pane's header: icon, title and a close button, over a rule. Anything
/// the pane wants on the right goes in `extra`. Returns whether the close
/// button was pressed.
pub fn pane_header(
    ui: &mut Ui,
    theme: &Palette,
    icon: Icon,
    title: &str,
    extra: impl FnOnce(&mut Ui),
) -> bool {
    let mut closed = false;
    ui.horizontal(|ui| {
        ui.set_height(theme::PANE_HEADER);
        icons::show(ui, icon, icons::INLINE, theme::rgb(theme.accent));
        ui.label(
            egui::RichText::new(title.to_uppercase())
                .small()
                .strong()
                .color(theme::rgb(theme.text)),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(ui, theme, Icon::Close, "Close (Esc)").clicked() {
                closed = true;
            }
            extra(ui);
        });
    });
    section_rule(ui, theme);
    ui.add_space(SPACE_SM);
    closed
}

/// A one-pixel rule the width of the space available.
pub fn section_rule(ui: &mut Ui, theme: &Palette) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 1.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0, theme::rgb(theme.border)),
    );
}

/// A labelled fraction bar: GPU time against its budget, say.
pub fn meter(ui: &mut Ui, theme: &Palette, fraction: f32, fill: Rgb, width: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 6.0), Sense::hover());
    let radius = CornerRadius::same(3);
    ui.painter()
        .rect_filled(rect, radius, theme::rgb(theme.raised));
    // A non-finite fraction would produce a NaN width, which egui paints as
    // nothing: a broken measurement would look like an empty bar.
    let target = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fraction = motion::value(ui.ctx(), response.id.with("level"), target);
    if fraction > 0.0 {
        let filled = Rect::from_min_size(
            rect.min,
            Vec2::new((rect.width() * fraction).max(2.0), rect.height()),
        );
        ui.painter().rect_filled(filled, radius, theme::rgb(fill));
    }
    response
}

/// An empty-state message centred in the space left: an icon, a title and a
/// line of detail. A pane with nothing in it has to say so, and say what to
/// do; a blank pane is indistinguishable from one that failed to load.
pub fn empty_state(ui: &mut Ui, theme: &Palette, icon: Icon, title: &str, detail: &str) {
    empty_state_with(ui, theme, icon, title, detail, |_| {});
}

/// [`empty_state`] with a way on, `action`, centred under the explanation:
/// the button is where the eye already is (D488).
pub fn empty_state_with(
    ui: &mut Ui,
    theme: &Palette,
    icon: Icon,
    title: &str,
    detail: &str,
    action: impl FnOnce(&mut Ui),
) {
    // The icon's top sits this far above the centre; in a short pane the
    // centre moves down so the icon never rides up over what is above
    // (U-09).
    const ABOVE: f32 = 34.0 + 14.0;
    let rect = ui.available_rect_before_wrap();
    // Wrapped, not truncated: the detail says what to do next, and an
    // instruction cut off mid-word is worse than none. Each wrapped line is
    // centred under the title, not left-aligned in a centred block.
    let mut job = egui::text::LayoutJob::simple(
        detail.to_string(),
        TextStyle::Small.resolve(ui.style()),
        theme::rgb(theme.text_muted),
        (rect.width() - SPACE_LG_X2).max(40.0),
    );
    job.halign = egui::Align::Center;
    let galley = ui.painter().layout_job(job);
    // Centred, but lifted in a short pane so the detail and a button under
    // it stay in view rather than at the bottom edge (D488).
    let under = 12.0 + galley.size().y + theme::SPACE_MD + BUTTON_HEIGHT + theme::SPACE_SM;
    let centre_y = rect
        .center()
        .y
        .min(rect.bottom() - under)
        .max(rect.top() + ABOVE);
    let centre = egui::pos2(rect.center().x, centre_y);
    let painter = ui.painter();
    icons::paint(
        painter,
        Rect::from_center_size(centre - Vec2::new(0.0, 34.0), Vec2::splat(28.0)),
        icon,
        theme::rgb(theme.text_faint),
    );
    painter.text(
        centre - Vec2::new(0.0, 6.0),
        Align2::CENTER_CENTER,
        title,
        FontId::new(15.0, egui::FontFamily::Proportional),
        theme::rgb(theme.text),
    );
    let bottom = centre.y + 12.0 + galley.size().y;
    ui.painter().galley(
        egui::pos2(centre.x, centre.y + 12.0),
        galley,
        theme::rgb(theme.text_muted),
    );
    let below = Rect::from_min_size(
        egui::pos2(rect.left(), bottom + theme::SPACE_MD),
        Vec2::new(rect.width(), BUTTON_HEIGHT * 2.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(below)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    action(&mut child);
    let end = child.min_rect().bottom().max(bottom);
    ui.allocate_space(Vec2::new(rect.width(), rect.height().max(end - rect.top())));
}

/// Twice [`theme::SPACE_LG`], the margin an empty state keeps from the pane
/// edge on both sides.
const SPACE_LG_X2: f32 = theme::SPACE_LG * 2.0;

/// What a banner is saying.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    /// Informational.
    Info,
    /// Something degraded but the show continues.
    Warning,
    /// Something failed.
    Error,
}

impl Tone {
    /// The colour of the tone in `theme`.
    #[must_use]
    pub fn colour(self, theme: &Palette) -> Rgb {
        match self {
            Self::Info => theme.info,
            Self::Warning => theme.warning,
            Self::Error => theme.danger,
        }
    }

    /// The icon that accompanies the tone, so it is never colour alone.
    #[must_use]
    pub fn icon(self) -> Icon {
        match self {
            Self::Info => Icon::Info,
            Self::Warning => Icon::Warning,
            Self::Error => Icon::Error,
        }
    }

    /// The word that accompanies the tone.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Info => "NOTICE",
            Self::Warning => "WARNING",
            Self::Error => "FAILED",
        }
    }
}

/// A banner: an icon, a tone word, a message, and buttons on the right.
/// Used for the things that must be visible without being a modal: a scene
/// that failed, a recovered context.
pub fn banner(
    ui: &mut Ui,
    theme: &Palette,
    tone: Tone,
    message: &str,
    buttons: impl FnOnce(&mut Ui),
) {
    banner_in(ui, theme, tone, message, buttons, false);
}

/// [`banner`] whose message is always shown whole, wrapped above its
/// buttons, never cut to one line: for a request someone must read before
/// answering (who is asking to control the show).
pub fn banner_whole(
    ui: &mut Ui,
    theme: &Palette,
    tone: Tone,
    message: &str,
    buttons: impl FnOnce(&mut Ui),
) {
    banner_in(ui, theme, tone, message, buttons, true);
}

fn banner_in(
    ui: &mut Ui,
    theme: &Palette,
    tone: Tone,
    message: &str,
    buttons: impl FnOnce(&mut Ui),
    whole: bool,
) {
    /// Below this width the message gets its own wrapped row instead of
    /// sharing the first one with the tone word and the buttons.
    const WIDE: f32 = 520.0;
    let colour = tone.colour(theme);
    let wide = !whole && ui.available_width() >= WIDE;
    // Called in the first row when wide, in a wrapping row of its own when
    // not: one or the other, never both.
    let mut buttons = Some(buttons);
    egui::Frame::new()
        .fill(theme::translucent(colour, 28))
        .stroke(Stroke::new(1.0, theme::rgb(colour)))
        .corner_radius(CornerRadius::same(theme::radius()))
        .inner_margin(theme::margin_xy(SPACE_SM, SPACE_XS))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                icons::show(ui, tone.icon(), icons::INLINE, theme::rgb(colour));
                ui.label(
                    egui::RichText::new(tone.word())
                        .small()
                        .strong()
                        .color(theme::rgb(colour)),
                );
                if !wide {
                    return;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(buttons) = buttons.take() {
                        buttons(ui);
                    }
                    // The message takes all the room the buttons leave and
                    // starts at its left, beside the tone word. Sized to
                    // the text, a right-to-left row put it against the
                    // buttons at the far edge (UI review S11).
                    let width = ui.available_width();
                    let galley = truncated(
                        ui,
                        message,
                        TextStyle::Body.resolve(ui.style()),
                        theme.text,
                        width,
                    );
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::new(width, galley.size().y), Sense::hover());
                    ui.painter()
                        .galley(rect.left_top(), galley, theme::rgb(theme.text));
                    // Painted, so a screen reader is told what it says.
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Label, true, message)
                    });
                    response.on_hover_text(message);
                });
            });
            if !wide {
                ui.label(egui::RichText::new(message).color(theme::rgb(theme.text)));
                // The buttons wrap onto as many rows as the width needs,
                // the first at the right edge as ever, so three of them
                // never push the banner wider than its surface.
                if let Some(buttons) = buttons.take() {
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
                        buttons,
                    );
                }
            }
        });
}

/// A key/value line for a details pane, painted so both columns share a
/// baseline.
pub fn kv_row(ui: &mut Ui, theme: &Palette, key: &str, value: &str, value_colour: Rgb) {
    /// The label column's width, so every value starts on one column.
    const KEY_WIDTH: f32 = 96.0;
    let height = ui.text_style_height(&TextStyle::Small);
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), height + SPACE_XS),
        Sense::hover(),
    );
    let font = TextStyle::Small.resolve(ui.style());
    ui.painter().galley(
        egui::pos2(rect.left(), rect.top()),
        truncated(ui, key, font.clone(), theme.text_muted, KEY_WIDTH),
        theme::rgb(theme.text_muted),
    );
    ui.painter().galley(
        egui::pos2(rect.left() + KEY_WIDTH, rect.top()),
        truncated(ui, value, font, value_colour, rect.width() - KEY_WIDTH),
        theme::rgb(value_colour),
    );
    response.on_hover_text(value);
}

/// [`kv_row`] whose value wraps onto more lines instead of being cut at the
/// edge (U-30): a renderer string with its driver version is the line a bug
/// report needs whole. The key stays on the first line.
pub fn kv_row_wrapped(ui: &mut Ui, theme: &Palette, key: &str, value: &str, value_colour: Rgb) {
    /// The label column's width, so every value starts on one column.
    const KEY_WIDTH: f32 = 96.0;
    let font = TextStyle::Small.resolve(ui.style());
    let width = (ui.available_width() - KEY_WIDTH).max(40.0);
    let mut job = egui::text::LayoutJob::single_section(
        value.to_string(),
        egui::TextFormat::simple(font.clone(), theme::rgb(value_colour)),
    );
    job.wrap.max_width = width;
    let value_galley = ui.painter().layout_job(job);
    let height = value_galley
        .size()
        .y
        .max(ui.text_style_height(&TextStyle::Small));
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), height + SPACE_XS),
        Sense::hover(),
    );
    ui.painter().galley(
        rect.min,
        truncated(ui, key, font, theme.text_muted, KEY_WIDTH),
        theme::rgb(theme.text_muted),
    );
    ui.painter().galley(
        egui::pos2(rect.left() + KEY_WIDTH, rect.top()),
        value_galley,
        theme::rgb(value_colour),
    );
    response.on_hover_text(value);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::Catalog;

    #[test]
    fn every_tone_has_a_distinct_icon_and_word() {
        let tones = [Tone::Info, Tone::Warning, Tone::Error];
        for (i, a) in tones.iter().enumerate() {
            for b in tones.iter().skip(i + 1) {
                assert!(a.icon() != b.icon(), "{a:?} and {b:?} share an icon");
                assert!(a.word() != b.word(), "{a:?} and {b:?} share a word");
            }
        }
    }

    #[test]
    fn every_tone_is_visible_against_every_themes_panel() {
        for theme in Catalog::load().themes() {
            for tone in [Tone::Info, Tone::Warning, Tone::Error] {
                let ratio = tone.colour(theme).contrast(theme.panel);
                assert!(
                    ratio >= 3.0,
                    "{}: {tone:?} is {ratio:.2}:1 against the panel",
                    theme.name
                );
            }
        }
    }

    /// The words of every text shape in `pass`, joined.
    fn words_in(pass: &crate::ui::testing::Pass) -> String {
        let mut seen = String::new();
        for clipped in &pass.shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                seen.push_str(text.galley.text());
                seen.push(' ');
            }
        }
        seen
    }

    /// Hovers the icon button that `tip` makes, for a second, and returns
    /// the words on screen.
    fn hovered_words(label: &str, tooltip: &str) -> String {
        let ctx = egui::Context::default();
        let theme = crate::palette::fallback().clone();
        theme::apply(&ctx, &theme, theme::Density::default());
        ctx.all_styles_mut(|style| style.interaction.tooltip_delay = 0.0);
        let mut words = String::new();
        for frame in 0..12 {
            let mut raw = crate::ui::testing::input(
                Vec2::new(400.0, 300.0),
                vec![egui::Event::PointerMoved(egui::pos2(30.0, 30.0))],
            );
            raw.time = Some(f64::from(frame) * 0.1);
            let pass = crate::ui::testing::run(&ctx, raw, |ui| {
                let _ = tool_button_fitted(ui, &theme, Icon::Star, label, false, tooltip, false);
            });
            words = words_in(&pass);
        }
        words
    }

    #[test]
    fn an_icon_buttons_tooltip_says_its_sentence_once() {
        let once = hovered_words("Sorted up. Click for down.", "Sorted up. Click for down.");
        assert_eq!(
            once.matches("Click for down").count(),
            1,
            "a button whose label and tooltip are one sentence says it once: {once:?}"
        );
        let named = hovered_words("Star", "Show the starred scenes");
        assert!(
            named.contains("Star. Show the starred scenes"),
            "a button whose tooltip adds to its name keeps both: {named:?}"
        );
    }

    #[test]
    fn a_whole_banner_shows_all_of_its_message_beside_wide_buttons() {
        let message = "Android at 192.168.1.31 wants to control the show, and a second \
                       sentence so that no single line of a 900 point window can hold it.";
        let ctx = egui::Context::default();
        let theme = crate::palette::fallback().clone();
        theme::apply(&ctx, &theme, theme::Density::default());
        let raw = crate::ui::testing::input(Vec2::new(900.0, 600.0), Vec::new());
        let pass = crate::ui::testing::run(&ctx, raw, |ui| {
            banner_whole(ui, &theme, Tone::Warning, message, |ui| {
                let _ = button(ui, &theme, None, "Deny");
                let _ = primary_button(ui, &theme, "Approve");
            });
        });
        let mut seen = String::new();
        for clipped in &pass.shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                for row in &text.galley.rows {
                    seen.extend(row.glyphs.iter().map(|g| g.chr));
                    seen.push(' ');
                }
            }
        }
        let squashed = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            squashed(&seen).contains(&squashed(message)),
            "every word of the request is on screen, none cut to an ellipsis: {seen}"
        );
        assert!(!seen.contains('\u{2026}'), "no ellipsis in {seen}");
    }

    /// Draws `f` in a headless egui pass and returns the size of what it
    /// allocated, so a widget's measured size can be tested without a GPU.
    fn size_of(f: impl FnOnce(&mut Ui, &Palette)) -> Vec2 {
        let ctx = egui::Context::default();
        let theme = crate::palette::fallback().clone();
        theme::apply(&ctx, &theme, theme::Density::default());
        let mut size = Vec2::ZERO;
        let mut f = Some(f);
        let _ = crate::ui::testing::run(
            &ctx,
            crate::ui::testing::input(Vec2::new(800.0, 600.0), Vec::new()),
            |ui| {
                let before = ui.min_rect();
                if let Some(f) = f.take() {
                    f(ui, &theme);
                }
                size = ui.min_rect().size() - before.size();
            },
        );
        size
    }

    #[test]
    fn a_scene_keeps_its_colour_and_different_scenes_differ() {
        let theme = crate::palette::fallback();
        assert_eq!(
            scene_colour(theme, "aurora"),
            scene_colour(theme, "aurora"),
            "stable"
        );
        let names = [
            "aurora",
            "plasma",
            "tunnel",
            "05-domain-warp",
            "11-script-orbits",
        ];
        let colours: Vec<Rgb> = names.iter().map(|n| scene_colour(theme, n)).collect();
        for (i, a) in colours.iter().enumerate() {
            for b in colours.iter().skip(i + 1) {
                assert!(a != b, "two scenes share {a:?}");
            }
        }
    }

    #[test]
    fn a_transport_button_is_big_enough_to_hit_on_stage() {
        let mut got = Vec2::ZERO;
        let _ = size_of(|ui, theme| {
            let response = transport_button(ui, theme, Icon::Play, Look::Normal, "Play");
            got = response.rect.size();
        });
        assert!(
            got.x >= 32.0 && got.y >= 32.0,
            "a transport button is {got:?}"
        );
    }

    #[test]
    fn a_nonsense_meter_fraction_draws_an_empty_bar_not_a_nan_one() {
        let mut width = f32::NAN;
        let _ = size_of(|ui, theme| {
            let response = meter(ui, theme, f32::NAN, theme.accent, 100.0);
            width = response.rect.width();
        });
        assert!(width.is_finite() && width > 0.0, "meter width {width}");
    }

    #[test]
    fn truncation_keeps_whole_words_where_it_can() {
        const WORDS: &str = "Original Strobe interpretation of a classic";
        let mut lines = Vec::new();
        let _ = size_of(|ui, theme| {
            let font = egui::TextStyle::Body.resolve(ui.style());
            let full = truncated(ui, WORDS, font.clone(), theme.text, 2000.0)
                .size()
                .x;
            for (text, width) in [
                (WORDS, full * 0.6),
                ("01-aurora-gradient-with-no-spaces", 60.0),
                (WORDS, full + 10.0),
            ] {
                let galley = truncated(ui, text, font.clone(), theme.text, width);
                lines.push((
                    galley.text().to_string(),
                    galley.size().x,
                    width,
                    galley.elided,
                ));
            }
        });
        let cut = lines.first().cloned().unwrap_or_default();
        let kept = cut.0.trim_end_matches('\u{2026}');
        assert!(
            cut.0.ends_with('\u{2026}') && WORDS.starts_with(kept),
            "cut with an ellipsis: {cut:?}"
        );
        assert!(
            WORDS
                .get(kept.len()..)
                .is_some_and(|rest| rest.starts_with(' ')),
            "after a whole word: {cut:?}"
        );
        assert!(cut.1 <= cut.2 + 0.5, "and it fits: {cut:?}");
        // egui elides at layout: the galley keeps the whole text and says
        // it was cut.
        let squashed = lines.get(1).cloned().unwrap_or_default();
        assert!(
            squashed.3 && squashed.1 <= squashed.2 + 0.5,
            "a name with no spaces is cut mid-word: {squashed:?}"
        );
        let whole = lines.get(2).map(|line| line.0.clone()).unwrap_or_default();
        assert_eq!(whole, WORDS, "a line that fits is whole");
    }

    #[test]
    fn a_banner_with_three_buttons_stays_inside_a_narrow_surface() {
        const SURFACE: f32 = 250.0;
        let ctx = egui::Context::default();
        let theme = crate::palette::fallback().clone();
        theme::apply(&ctx, &theme, theme::Density::default());
        let mut used = Rect::NOTHING;
        let _ = crate::ui::testing::run(
            &ctx,
            crate::ui::testing::input(Vec2::new(800.0, 600.0), Vec::new()),
            |ui| {
                let area = Rect::from_min_size(egui::pos2(300.0, 20.0), Vec2::new(SURFACE, 400.0));
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(area)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                banner(
                    &mut child,
                    &theme,
                    Tone::Error,
                    "01-scene-0 did not load: main.glsl:42: unknown identifier. Nothing is playing.",
                    |ui| {
                        for label in ["Open in Editor", "Dismiss", "Diagnostics"] {
                            let _ = button(ui, &theme, None, label);
                        }
                    },
                );
                used = child.min_rect();
            },
        );
        assert!(
            used.left() >= 300.0 - 0.5 && used.right() <= 300.0 + SURFACE + 0.5,
            "the banner spans {used:?}, outside the surface it was given"
        );
    }

    #[test]
    fn a_banners_message_is_there_for_a_screen_reader_at_any_width() {
        // Beside its buttons the message is painted, not a label, and a
        // screen reader was given the tone word and Dismiss alone.
        let message = "Nothing was copied: another program has the clipboard open.";
        for width in [400.0, 900.0] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let drawn = crate::ui::testing::run(
                &ctx,
                crate::ui::testing::input(Vec2::new(width, 200.0), Vec::new()),
                |ui| {
                    banner(
                        ui,
                        crate::palette::fallback(),
                        Tone::Warning,
                        message,
                        |_| {},
                    )
                },
            );
            let read = drawn.accesskit.is_some_and(|tree| {
                tree.nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some(message) || node.value() == Some(message))
            });
            assert!(read, "{width} wide");
        }
    }
}

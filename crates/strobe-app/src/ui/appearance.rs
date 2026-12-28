// ============================================================================
// Module:       strobe_app::ui::appearance
// Description:  Settings > Appearance: the theme cards with a preview under
//               the pointer, the theme's own controls, the sidebar, the
//               window and how Strobe starts.
//
// Dependencies: egui; super::{controls, form, icon, model, theme, widgets},
//               crate::{icon, palette, prefs, theme_tweak}
// ============================================================================

//! How the control window looks and behaves (D1366, D1367).
//!
//! The themes are cards that draw themselves: each has its own surfaces,
//! accent, status colours and corners, so they are chosen by eye. Resting
//! the pointer on one shows the whole window in it; leaving puts the chosen
//! theme back, and only a click chooses.
//!
//! Under them are the controls that change the chosen theme
//! ([`crate::theme_tweak`]). Each theme keeps its own changes.

use super::controls;
use super::form::{self, Row};
use super::icon as icons;
use super::model::{Action, Model};
use super::state::UiState;
use super::theme::{self, SPACE_SM, SPACE_XS};
use super::widgets;
use crate::color::Rgb;
use crate::icon::Icon;
use crate::palette::{Corners, Mode, Palette};
use crate::prefs::{Clock, StartView, Tooltips};
use crate::theme_tweak::ACCENTS;
use egui::{CornerRadius, Rect, Response, Sense, Stroke, Ui, Vec2};

/// The theme cards' heading, also their entry in Settings' search.
pub const THEME: &str = "Theme";
/// The accent row's title.
pub const ACCENT: &str = "Accent";
/// The background-tint row's title.
pub const TINT: &str = "Background tint";
/// The brightness row's title.
pub const BRIGHTNESS: &str = "Brightness";
/// The contrast row's title.
pub const CONTRAST: &str = "Text contrast";
/// The corners row's title.
pub const CORNERS: &str = "Corners";
/// The row that puts a theme back as it ships.
pub const RESET: &str = "Reset this theme";
/// The sidebar-labels row's title.
pub const LABELS: &str = "Sidebar labels";
/// The hover row's title.
pub const REVEAL: &str = "Open sidebar on hover";
/// The density row's title.
pub const DENSITY: &str = "Density";
/// The interface-size row's title.
pub const INTERFACE_SIZE: &str = "Interface size";
/// The title-bar row's title.
pub const TITLE_BAR: &str = "Strobe title bar";
/// The clock row's title.
pub const CLOCK: &str = "Clock";
/// The help-bar row's title.
pub const HELP_BAR: &str = "Help bar";
/// The tooltips row's title.
pub const TOOLTIPS: &str = "Tooltips";
/// The motion row's title.
pub const REDUCE_MOTION: &str = "Reduce motion";
/// The start-view row's title.
pub const START_VIEW: &str = "Open on";
/// The maximised row's title.
pub const START_MAXIMISED: &str = "Start maximised";

/// The accents' names, in [`ACCENTS`]' order.
const ACCENT_NAMES: [&str; 8] = [
    "Cyan", "Blue", "Violet", "Pink", "Red", "Orange", "Yellow", "Green",
];

/// The widest a dropdown grows.
const SELECT_WIDTH: f32 = 220.0;
/// The narrowest a theme card gets.
const CARD_WIDTH: f32 = 136.0;
/// The height of a card's picture, and of the name under it.
const PICTURE: f32 = 76.0;
const NAME: f32 = 28.0;
/// The size of an accent's button.
const DOT: f32 = 24.0;

/// Draws the page's groups, apart from the layouts.
pub fn show(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    themes(ui, model.ui, theme);
    customise(ui, model.ui, theme);
    window(ui, model.ui, theme, actions);
    sidebar(ui, model.ui, theme);
    start(ui, model.ui, theme);
}

/// A row whose control is a dropdown of `options`; the choice, when it
/// changes.
fn choice<T: PartialEq + Copy>(
    group: &mut form::Group<'_>,
    row: Row<'_>,
    name: &'static str,
    current: T,
    options: &[(T, &str)],
) -> Option<T> {
    group.row(row, |ui| {
        let mut chosen = current;
        let width = ui.available_width().min(SELECT_WIDTH);
        widgets::select(ui, name, name, &mut chosen, options, width)
            .changed()
            .then_some(chosen)
    })
}

/// Every theme as a card.
fn themes(ui: &mut Ui, state: &mut UiState, theme: &Palette) {
    let mut chosen = None;
    let mut under = None;
    form::wide_group(ui, theme, THEME, |group| {
        for (source, reason) in state.catalog().problems() {
            group.block(|ui| {
                widgets::status_chip(
                    ui,
                    Icon::Warning,
                    &format!("Theme file {source} not used: {reason}"),
                    theme.warning,
                );
            });
        }
        group.block(|ui| {
            super::cache::spacing(ui, Vec2::splat(SPACE_SM), None);
            let room = ui.available_width();
            let across = ((room + SPACE_SM) / (CARD_WIDTH + SPACE_SM))
                .floor()
                .max(1.0);
            let width = (room - SPACE_SM * (across - 1.0)) / across;
            for row in state.catalog().themes().chunks(across as usize) {
                ui.horizontal(|ui| {
                    for palette in row {
                        let on = palette.id == state.theme_id();
                        let card = card(ui, theme, palette, on, width);
                        if card.clicked() {
                            chosen = Some(palette.id.clone());
                        } else if card.hovered() && !on {
                            under = Some(palette.id.clone());
                        }
                    }
                });
            }
        });
    });
    if let Some(id) = chosen {
        state.set_theme(&id);
    } else {
        let rested = rested(ui, under);
        state.preview_theme(rested.as_deref());
    }
}

/// `under` once the pointer has rested on it: sweeping over the cards does
/// not flash every theme on the way.
fn rested(ui: &Ui, under: Option<String>) -> Option<String> {
    /// How long it rests first, in seconds.
    const REST: f64 = 0.15;
    let id = egui::Id::unique("theme-under-pointer");
    let now = ui.input(|input| input.time);
    let Some(under) = under else {
        ui.data_mut(|data| data.remove::<(String, f64)>(id));
        return None;
    };
    let since = ui
        .data(|data| data.get_temp::<(String, f64)>(id))
        .filter(|(before, _)| *before == under)
        .map(|(_, since)| since);
    let Some(since) = since else {
        ui.data_mut(|data| data.insert_temp(id, (under, now)));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(REST));
        return None;
    };
    (now - since >= REST).then_some(under)
}

/// One theme: a small window in its colours, and its name.
fn card(ui: &mut Ui, theme: &Palette, palette: &Palette, on: bool, width: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, PICTURE + NAME), Sense::click());
    let radius = CornerRadius::same(theme::radius_lg());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(rect) {
        let edge = if on {
            Stroke::new(2.0, theme::rgb(theme.accent))
        } else if response.hovered() {
            Stroke::new(1.0, theme::rgb(theme.border_strong))
        } else {
            Stroke::new(1.0, theme::rgb(theme.border))
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            radius,
            theme::rgb(theme.panel),
            edge,
            egui::StrokeKind::Inside,
        );
        let picture = Rect::from_min_size(rect.min, Vec2::new(width, PICTURE)).shrink(SPACE_XS);
        paint_window(painter, palette, picture);
        let line = rect.bottom() - NAME / 2.0;
        let mark = Vec2::splat(icons::INLINE);
        let mode = match palette.mode {
            Mode::Dark => Icon::Moon,
            Mode::Light => Icon::Sun,
        };
        let left = rect.left() + SPACE_SM;
        icons::paint(
            painter,
            Rect::from_center_size(egui::pos2(left + mark.x / 2.0, line), mark),
            mode,
            theme::rgb(theme.text_muted),
        );
        let mut right = rect.right() - SPACE_SM;
        if on {
            right -= mark.x;
            icons::paint(
                painter,
                Rect::from_center_size(egui::pos2(right + mark.x / 2.0, line), mark),
                Icon::Check,
                theme::rgb(theme.accent),
            );
        }
        let left = left + mark.x + SPACE_XS;
        let font = theme::description_font();
        let name = widgets::truncated(ui, &palette.name, font, theme.text, right - left);
        ui.painter().galley(
            egui::pos2(left, line - name.size().y / 2.0),
            name,
            theme::rgb(theme.text),
        );
    }
    widgets::accessible(
        ui,
        &response,
        egui::Role::RadioButton,
        &palette.name,
        Some(on),
        radius,
    );
    response
}

/// Strobe's window in `palette`, small: a sidebar, two cards of text, a
/// button and the status colours.
fn paint_window(painter: &egui::Painter, palette: &Palette, rect: Rect) {
    let round = |share: u8| CornerRadius::same(palette.corners.radius_lg() / share);
    let fill = |at: Rect, radius: CornerRadius, colour: Rgb| {
        painter.rect_filled(at, radius, theme::rgb(colour));
    };
    let unit = rect.height() / 17.0;
    let at = |x: f32, y: f32, w: f32, h: f32| {
        Rect::from_min_size(rect.min + Vec2::new(x, y) * unit, Vec2::new(w, h) * unit)
    };
    let across = rect.width() / unit;
    painter.rect(
        rect,
        round(1),
        theme::rgb(palette.app),
        Stroke::new(1.0, theme::rgb(palette.border)),
        egui::StrokeKind::Inside,
    );
    // The sidebar, its first entry chosen.
    fill(at(1.0, 1.0, 4.0, 15.0), round(2), palette.panel);
    for (row, colour) in [palette.accent, palette.control, palette.control]
        .into_iter()
        .enumerate()
    {
        let y = 2.0 + row as f32 * 3.0;
        fill(at(2.0, y, 2.0, 2.0), round(4), colour);
    }
    // Two cards with a title and a line of text each.
    let wide = (across - 8.0) / 2.0;
    for (x, title) in [(6.0, palette.text), (7.0 + wide, palette.accent)] {
        fill(at(x, 1.0, wide, 9.0), round(2), palette.raised);
        fill(at(x + 1.0, 2.5, wide * 0.55, 1.4), round(8), title);
        fill(
            at(x + 1.0, 5.0, wide - 2.0, 1.0),
            round(8),
            palette.text_muted,
        );
        fill(
            at(x + 1.0, 7.0, wide * 0.6, 1.0),
            round(8),
            palette.text_faint,
        );
    }
    fill(at(6.0, 11.5, wide, 4.0), round(2), palette.accent);
    for (index, colour) in [palette.success, palette.warning, palette.danger]
        .into_iter()
        .enumerate()
    {
        let x = 7.5 + wide + index as f32 * 3.0;
        painter.circle_filled(at(x, 12.5, 2.0, 2.0).center(), unit, theme::rgb(colour));
    }
}

/// The chosen theme's own controls (D1366).
fn customise(ui: &mut Ui, state: &mut UiState, theme: &Palette) {
    let before = state.theme_tweak();
    let mut tweak = before.clone();
    form::group(ui, theme, "Customise", |group| {
        group.wide_row(
            Row::new(ACCENT)
                .icon(Icon::Appearance)
                .description("Pick one, or mix your own."),
            |ui| {
                let now = theme.accent;
                // The column fills from the right: the picker is last.
                let mut mixed = [now.r, now.g, now.b].map(|part| f32::from(part) / 255.0);
                if controls::swatch(ui, theme, &mut mixed, Vec2::new(DOT * 1.5, DOT)).changed() {
                    let [r, g, b] = mixed.map(|part| (part * 255.0).round() as u8);
                    tweak.accent = Some(Rgb::new(r, g, b).to_hex());
                }
                for (accent, name) in ACCENTS.into_iter().zip(ACCENT_NAMES).rev() {
                    let hex = accent.to_hex();
                    let on = tweak.accent.as_ref() == Some(&hex);
                    if dot(ui, theme, accent, name, on).clicked() {
                        tweak.accent = Some(hex);
                    }
                }
            },
        );
        for (name, icon, about, least, value) in [
            (
                TINT,
                Icon::Appearance,
                "Colours the background with the accent.",
                0.0,
                &mut tweak.tint,
            ),
            (
                BRIGHTNESS,
                Icon::Sun,
                "Darker or lighter surfaces.",
                -100.0,
                &mut tweak.brightness,
            ),
            (
                CONTRAST,
                Icon::Contrast,
                "Stronger text and borders.",
                0.0,
                &mut tweak.contrast,
            ),
        ] {
            group.row(Row::new(name).icon(icon).description(about), |ui| {
                let mut percent = *value * 100.0;
                if form::slider(ui, theme, name, &mut percent, least..=100.0, 0.0, ("%", 0))
                    .changed()
                {
                    *value = percent.round() / 100.0;
                }
            });
        }
        let options = Corners::ALL.map(|corners| (corners, corners.label()));
        if let Some(corners) = choice(
            group,
            Row::new(CORNERS).icon(Icon::Layout),
            CORNERS,
            theme.corners,
            &options,
        ) {
            tweak.corners = Some(corners);
        }
        let changed = !tweak.is_default();
        group.row(
            Row::new(RESET)
                .icon(Icon::Reset)
                .enabled(changed)
                .description("Each theme keeps its own changes."),
            |ui| {
                if widgets::button(ui, theme, None, "Reset").clicked() {
                    tweak = crate::theme_tweak::ThemeTweak::default();
                }
            },
        );
    });
    if tweak != before {
        state.set_theme_tweak(tweak);
    }
}

/// One accent to pick: a disc of it, ringed when it is the one in force.
fn dot(ui: &mut Ui, theme: &Palette, colour: Rgb, name: &str, on: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(DOT), Sense::click());
    let painter = ui.painter();
    let radius = DOT / 2.0 - 3.0;
    painter.circle_filled(rect.center(), radius, theme::rgb(colour));
    if on || response.hovered() {
        let ring = if on { theme.text } else { theme.border_strong };
        painter.circle_stroke(
            rect.center(),
            DOT / 2.0 - 1.0,
            Stroke::new(1.5, theme::rgb(ring)),
        );
    }
    widgets::accessible(
        ui,
        &response,
        egui::Role::RadioButton,
        name,
        Some(on),
        CornerRadius::same((DOT / 2.0) as u8),
    );
    super::help::hovered(
        response.on_hover_cursor(egui::CursorIcon::PointingHand),
        name,
    )
}

/// The window's size, its bars and its motion.
fn window(ui: &mut Ui, state: &mut UiState, theme: &Palette, actions: &mut Vec<Action>) {
    form::group(ui, theme, "Window", |group| {
        let options = theme::Density::ALL.map(|density| (density, density.label()));
        if let Some(density) = choice(
            group,
            Row::new(DENSITY)
                .icon(Icon::Density)
                .description("Compact fits more on a small screen."),
            DENSITY,
            state.density(),
            &options,
        ) {
            state.set_density(density);
        }
        group.row(
            Row::new(INTERFACE_SIZE)
                .icon(Icon::TextSize)
                .description("Also Ctrl+= and Ctrl+-."),
            |ui| {
                let mut percent = state.interface_size() as f32;
                let slider = form::slider(
                    ui,
                    theme,
                    INTERFACE_SIZE,
                    &mut percent,
                    crate::prefs::MIN_INTERFACE_SIZE as f32
                        ..=crate::prefs::MAX_INTERFACE_SIZE as f32,
                    crate::prefs::DEFAULT_INTERFACE_SIZE as f32,
                    ("%", 0),
                );
                if slider.changed() {
                    state.set_interface_size(percent.round() as u32);
                }
            },
        );
        let mut custom = state.custom_title_bar;
        let row = Row::new(TITLE_BAR)
            .icon(Icon::WindowMaximise)
            .description("Off uses the system's title bar.");
        if group.toggle(row, &mut custom).changed() {
            actions.push(Action::SetCustomTitleBar(custom));
        }
        let options = Clock::ALL.map(|clock| (clock, clock.label()));
        if let Some(clock) = choice(
            group,
            Row::new(CLOCK)
                .icon(Icon::Tempo)
                .enabled(custom)
                .description("In Strobe's title bar."),
            CLOCK,
            state.interface.clock,
            &options,
        ) {
            state.interface.clock = clock;
        }
        group.toggle(
            Row::new(HELP_BAR)
                .icon(Icon::Info)
                .description("The line of help along the bottom."),
            &mut state.interface.help_bar,
        );
        let options = Tooltips::ALL.map(|tooltips| (tooltips, tooltips.label()));
        if let Some(tooltips) = choice(
            group,
            Row::new(TOOLTIPS)
                .icon(Icon::Chat)
                .description("How soon they show."),
            TOOLTIPS,
            state.interface.tooltips,
            &options,
        ) {
            state.set_tooltips(tooltips);
        }
        let mut reduced = state.reduced_motion();
        let row = Row::new(REDUCE_MOTION).icon(Icon::Motion).description(
            if state.reduced_motion_follows_system() {
                "Fewer animations. Following your system's setting."
            } else {
                "Fewer animations."
            },
        );
        if group.toggle(row, &mut reduced).changed() {
            state.set_reduced_motion(reduced);
        }
    });
}

/// The sidebar (D1367).
fn sidebar(ui: &mut Ui, state: &mut UiState, theme: &Palette) {
    form::group(ui, theme, "Sidebar", |group| {
        let interface = &mut state.interface;
        group.toggle(
            Row::new(LABELS)
                .icon(Icon::Sidebar)
                .description("Off shows only icons."),
            &mut interface.sidebar_labels,
        );
        group.toggle(
            Row::new(REVEAL)
                .icon(Icon::Pin)
                .description("When it shows only icons."),
            &mut interface.sidebar_reveal,
        );
    });
}

/// What Strobe opens with.
fn start(ui: &mut Ui, state: &mut UiState, theme: &Palette) {
    form::group(ui, theme, "When Strobe starts", |group| {
        let options = StartView::ALL.map(|view| (view, view.label()));
        if let Some(view) = choice(
            group,
            Row::new(START_VIEW).icon(Icon::Library),
            START_VIEW,
            state.interface.start_view,
            &options,
        ) {
            state.interface.start_view = view;
        }
        group.toggle(
            Row::new(START_MAXIMISED).icon(Icon::Fullscreen),
            &mut state.interface.start_maximised,
        );
    });
}

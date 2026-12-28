// ============================================================================
// Module:       strobe_app::ui::form
// Description:  The layout grammar for a page of settings: the page column,
//               the group card, the setting row, and the controls that sit
//               in a row (toggle switch, text field, slider).
//
// Dependencies: egui; super::{theme, widgets, motion}, crate::{icon, palette,
//               color}
// ============================================================================

//! How a page of settings is laid out (UI review section 4).
//!
//! The panes had widgets but no grammar: a label, then its control on the
//! next line, then a grey paragraph, at one type size, so every page read
//! as a wall of text. This module is the grammar, and every page of
//! settings is built from it:
//!
//! - [`page`]: a column no wider than [`MAX_WIDTH`], under the page's title,
//!   so a short form does not stretch across a projector-width window.
//! - [`group`]: a heading over a card, its rows divided by hairlines.
//! - [`Group::row`]: one setting. Its title (and a status chip) and a
//!   one-line description on the left; its control right-aligned in a fixed
//!   column. Narrower than [`STACK_BELOW`], the control drops under the
//!   text instead.
//! - [`Group::toggle`]: a row whose control is a [`toggle`] switch. A click
//!   anywhere on the row flips it, as a checkbox's label does.
//! - [`Group::block`]: content that is not one setting: a list, a banner, a
//!   pairing code.
//!
//! ## Controls sit right-aligned
//!
//! A row's control column lays out right to left, so the first widget a
//! closure adds is the rightmost. [`slider`] and [`field`] lay themselves out
//! left to right inside it, so a slider's number stays on its right.
//!
//! ## Revealing a row
//!
//! Search results ask for one row to be shown: [`reveal`] names it, and the
//! row with that title scrolls itself into view on its next draw and lights
//! up, fading over [`FLASH`] seconds.

use super::controls;
use super::motion;
use super::theme::{self, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS};
use super::widgets;
use crate::color::Rgb;
use crate::icon::Icon;
use crate::palette::Palette;
use egui::{Align, Layout, Rect, Response, Sense, Stroke, Ui, Vec2};
use std::cell::RefCell;

#[cfg(test)]
thread_local! {
    /// The title of every row drawn, for the test that each can be searched
    /// for.
    pub(in crate::ui) static ROWS: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The widest a page's column gets. Microsoft's settings guidance says about
/// 1000 px; a column of rows with a 300-point control column reads well
/// narrower than that, and the rest of a wide window stays empty rather
/// than stretching the gap between a title and its control.
pub const MAX_WIDTH: f32 = 760.0;

/// Below this row width the control goes under its text: side by side, the
/// text column would wrap a description into a word per line.
pub const STACK_BELOW: f32 = 460.0;

/// How long a revealed row stays lit, in seconds.
pub const FLASH: f64 = 1.6;

/// The most of a row's width an ordinary control column takes; the words
/// keep the rest.
const NARROW_SHARE: f32 = 0.45;

/// How many ordinary control columns wide a [`Group::wide_row`]'s is.
const WIDE: f32 = 1.45;

/// The most of a row's width a wide control column takes.
const WIDE_SHARE: f32 = 0.6;

/// The most of a row's width the words give up to a control that spills out
/// of its column.
const MOST_FOR_CONTROL: f32 = 0.7;

/// A row's icon, in points.
const ROW_ICON: f32 = 18.0;

/// A switch's track.
const SWITCH: Vec2 = Vec2::new(52.0, 32.0);

/// The width of a row's control column at the density in force.
#[must_use]
pub fn control_width() -> f32 {
    match theme::density() {
        theme::Density::Comfortable => 300.0,
        theme::Density::Compact => 260.0,
    }
}

/// The row asked to be shown, and when it was asked.
struct Reveal {
    title: String,
    since: Option<f64>,
}

thread_local! {
    /// The row [`reveal`] named, until its flash has faded.
    static REVEAL: RefCell<Option<Reveal>> = const { RefCell::new(None) };
}

/// Asks for the row titled `title` to scroll into view and light up the
/// next time it is drawn.
pub fn reveal(title: &str) {
    REVEAL.with(|reveal| {
        reveal.replace(Some(Reveal {
            title: title.to_owned(),
            since: None,
        }));
    });
}

/// How lit the row titled `title` is now, 0..=1, scrolling it into view the
/// first time it is asked about. Zero for every other row.
fn flash(ui: &Ui, title: &str, rect: Rect) -> f32 {
    let now = ui.input(|input| input.time);
    REVEAL.with(|reveal| {
        let mut reveal = reveal.borrow_mut();
        let Some(current) = reveal.as_mut().filter(|current| current.title == title) else {
            return 0.0;
        };
        let since = *current.since.get_or_insert_with(|| {
            ui.scroll_to_rect(rect, Some(Align::Center));
            now
        });
        let age = now - since;
        if age >= FLASH {
            *reveal = None;
            return 0.0;
        }
        ui.ctx().request_repaint();
        // Held for the first half, faded over the second.
        let fade = ((FLASH - age) / (FLASH / 2.0)).clamp(0.0, 1.0) as f32;
        motion::ease_out(fade)
    })
}

/// A page: the title, an optional line under it, and `add`'s groups, in a
/// column no wider than [`MAX_WIDTH`] at the left of the space. An empty
/// `title` draws none: a pane whose header already says the word (Import,
/// Playlist, Mappings) does not repeat it as a heading right under it.
pub fn page<R>(
    ui: &mut Ui,
    theme: &Palette,
    title: &str,
    lede: Option<&str>,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    page_within(ui, theme, title, lede, MAX_WIDTH, false, add)
}

/// [`page`] for a page made of [`group`]s: with `columns`, and room for two,
/// they go side by side, each new one under the shorter column (D1369).
pub fn page_of_groups<R>(
    ui: &mut Ui,
    theme: &Palette,
    title: &str,
    lede: &str,
    columns: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let room = ui.available_width();
    if !columns || room < COLUMN_MIN * 2.0 + SPACE_LG {
        return page(ui, theme, title, Some(lede), add);
    }
    let widest = MAX_WIDTH * 2.0 + SPACE_LG;
    page_within(ui, theme, title, Some(lede), widest, true, add)
}

/// A page no wider than `widest`, its groups in two `columns` or one.
fn page_within<R>(
    ui: &mut Ui,
    theme: &Palette,
    title: &str,
    lede: Option<&str>,
    widest: f32,
    columns: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let width = ui.available_width().min(widest);
    ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        if !title.is_empty() {
            ui.label(
                egui::RichText::new(title)
                    .font(theme::title_font())
                    .color(theme::rgb(theme.text)),
            );
        }
        if let Some(lede) = lede {
            if !title.is_empty() {
                ui.add_space(SPACE_XS);
            }
            description(ui, lede, theme.text_muted);
        }
        let before = COLUMNS.replace(columns.then(|| {
            let top = ui.cursor().top();
            Columns {
                page: ui.scope_id().with(title),
                left: ui.cursor().left(),
                width: (width - SPACE_LG) / 2.0,
                bottoms: [top; 2],
                cursor: top,
            }
        }));
        let result = add(ui);
        COLUMNS.set(before);
        result
    })
    .inner
}

/// The narrowest a column of groups gets when there are two.
const COLUMN_MIN: f32 = 500.0;

/// Two columns of groups being filled.
#[derive(Clone, Copy)]
struct Columns {
    page: egui::Id,
    left: f32,
    width: f32,
    /// Where the next group in each column starts.
    bottoms: [f32; 2],
    /// Where the page's own cursor was left.
    cursor: f32,
}

thread_local! {
    /// The page's columns while its groups are added.
    static COLUMNS: std::cell::Cell<Option<Columns>> = const { std::cell::Cell::new(None) };
}

/// Places a group in the page's columns, or where `ui` is without them.
/// `wide` takes both.
fn placed<R>(ui: &mut Ui, heading: &str, wide: bool, add: impl FnOnce(&mut Ui) -> R) -> R {
    // Taken: a group inside this one is laid out in it.
    let Some(mut columns) = COLUMNS.take() else {
        return add(ui);
    };
    let now = ui.cursor().top();
    // Something else was drawn since (a banner): both go on under it.
    if now > columns.cursor + SPACE_LG {
        columns.bottoms = [now; 2];
    }
    let [left, right] = columns.bottoms;
    let key = columns.page.with(("column", heading));
    let (column, top, width) = if wide {
        (0, left.max(right), columns.width * 2.0 + SPACE_LG)
    } else {
        // Where it was put first, or a group that opens a row would send the
        // ones after it across.
        let column = ui
            .data(|data| data.get_temp::<usize>(key))
            .unwrap_or_else(|| {
                let column = usize::from(right < left);
                ui.data_mut(|data| data.insert_temp(key, column));
                column
            });
        let top = if column == 0 { left } else { right };
        (column, top, columns.width)
    };
    let x = columns.left + column as f32 * (columns.width + SPACE_LG);
    let area = Rect::from_min_max(
        egui::pos2(x, top),
        egui::pos2(x + width, ui.max_rect().bottom().max(top)),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(heading)
            .max_rect(area)
            .layout(Layout::top_down(Align::Min)),
    );
    let result = add(&mut child);
    let bottom = child.min_rect().bottom() + ui.spacing().item_spacing.y;
    if wide {
        columns.bottoms = [bottom; 2];
    } else if let Some(end) = columns.bottoms.get_mut(column) {
        *end = bottom;
    }
    let [left, right] = columns.bottoms;
    let end = left.max(right).max(now);
    ui.allocate_rect(
        Rect::from_min_max(
            egui::pos2(columns.left, now),
            egui::pos2(columns.left + columns.width * 2.0 + SPACE_LG, end),
        ),
        Sense::hover(),
    );
    columns.cursor = ui.cursor().top();
    COLUMNS.set(Some(columns));
    result
}

/// A wrapped line of description text in `colour`.
fn description(ui: &mut Ui, text: &str, colour: Rgb) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .font(theme::description_font())
                .color(theme::rgb(colour)),
        )
        .wrap(),
    );
}

/// One setting's words: its title, a status chip, what it does, and a note
/// (a failure, the app's own line) under that.
#[derive(Clone, Copy, Debug)]
pub struct Row<'a> {
    title: &'a str,
    icon: Option<Icon>,
    description: Option<&'a str>,
    status: Option<(Icon, &'a str, Rgb)>,
    note: Option<(&'a str, Rgb)>,
    enabled: bool,
    stacked: bool,
}

impl<'a> Row<'a> {
    /// A row titled `title`.
    #[must_use]
    pub const fn new(title: &'a str) -> Self {
        Self {
            title,
            icon: None,
            description: None,
            status: None,
            note: None,
            enabled: true,
            stacked: false,
        }
    }

    /// Whether the setting can be changed now. A disabled row is drawn
    /// faint, and its description should say why (Microsoft's guidance:
    /// never a dead control with no reason).
    #[must_use]
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Puts the control under the words, the row's full width, at any width:
    /// for a path or an address that needs the room more than the words
    /// need a column of their own. Controls still lay out right to left.
    #[must_use]
    pub const fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }

    /// An icon before the words, for the eye to find the row by (D1369).
    #[must_use]
    pub const fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// What the setting does, in a line under the title.
    #[must_use]
    pub const fn description(mut self, text: &'a str) -> Self {
        self.description = Some(text);
        self
    }

    /// A status chip after the title: an icon, a word, its colour. A chip
    /// that only says what the switch or button beside it already says
    /// ([`is_plain_state`]: "On", "Off", "Shown", "Hidden") is left out
    /// (U-27); a state the control does not show ("Starting", "Waiting",
    /// "Listening on ...") still draws.
    #[must_use]
    pub fn status(mut self, icon: Icon, text: &'a str, colour: Rgb) -> Self {
        self.status = (!is_plain_state(text)).then_some((icon, text, colour));
        self
    }

    /// A line under the description in `colour`: what the app says about
    /// the setting now.
    #[must_use]
    pub const fn note(mut self, text: &'a str, colour: Rgb) -> Self {
        self.note = Some((text, colour));
        self
    }

    /// Draws the words in a column `ui` has already sized.
    fn show(&self, ui: &mut Ui, theme: &Palette) {
        let Some(icon) = self.icon else {
            return self.words(ui, theme);
        };
        ui.horizontal_top(|ui| {
            super::cache::spacing_x(ui, SPACE_MD);
            // Centred on the title's line.
            let line = ui
                .text_style_height(&egui::TextStyle::Body)
                .max(ui.spacing().interact_size.y);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(ROW_ICON, line), Sense::hover());
            super::icon::paint(
                ui.painter(),
                Rect::from_center_size(rect.center(), Vec2::splat(ROW_ICON)),
                icon,
                theme::rgb(theme.text_muted),
            );
            ui.vertical(|ui| self.words(ui, theme));
        });
    }

    /// The title, the chip and the lines under them.
    fn words(&self, ui: &mut Ui, theme: &Palette) {
        // The row's own layout zeroes the horizontal gap; the title and its
        // chip need one.
        super::cache::spacing(ui, Vec2::new(SPACE_SM, SPACE_XS / 2.0), None);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(self.title).color(theme::rgb(theme.text)));
            if let Some((icon, text, colour)) = self.status {
                widgets::status_chip(ui, icon, text, colour);
            }
        });
        if let Some(text) = self.description {
            description(ui, text, theme.text_muted);
        }
        if let Some((text, colour)) = self.note {
            description(ui, text, colour);
        }
    }
}

/// Whether a chip's word only restates a switch or a Show/Hide button.
pub fn is_plain_state(word: &str) -> bool {
    ["On", "Off", "Shown", "Hidden"].contains(&word)
}

/// A heading over a card of rows.
pub fn group<R>(
    ui: &mut Ui,
    theme: &Palette,
    heading: &str,
    add: impl FnOnce(&mut Group<'_>) -> R,
) -> R {
    placed(ui, heading, false, |ui| card(ui, theme, heading, add))
}

/// [`group`] across both columns of a [`page_of_groups`].
pub fn wide_group<R>(
    ui: &mut Ui,
    theme: &Palette,
    heading: &str,
    add: impl FnOnce(&mut Group<'_>) -> R,
) -> R {
    placed(ui, heading, true, |ui| card(ui, theme, heading, add))
}

/// The heading and the card.
fn card<R>(
    ui: &mut Ui,
    theme: &Palette,
    heading: &str,
    add: impl FnOnce(&mut Group<'_>) -> R,
) -> R {
    ui.add_space(SPACE_LG);
    let title = ui.label(
        egui::RichText::new(heading)
            .font(theme::heading_font())
            .color(theme::rgb(theme.text)),
    );
    // A search can name a whole group (Keyboard shortcuts): scroll to it
    // and light the heading the way a row lights.
    let lit = flash(ui, heading, title.rect);
    if lit > 0.0 {
        let alpha = (lit * 60.0).round().clamp(0.0, 255.0) as u8;
        ui.painter().rect_filled(
            title.rect.expand2(Vec2::new(SPACE_MD, 2.0)),
            theme::radius(),
            theme::translucent(theme.accent, alpha),
        );
    }
    ui.add_space(SPACE_SM);
    egui::Frame::new()
        .fill(theme::rgb(theme.raised))
        .stroke(Stroke::new(1.0, theme::rgb(theme.border)))
        .corner_radius(egui::CornerRadius::same(theme::radius_lg()))
        .inner_margin(theme::margin_xy(SPACE_MD, 0.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            super::cache::spacing_y(ui, 0.0);
            let mut group = Group { ui, theme, rows: 0 };
            add(&mut group)
        })
        .inner
}

/// A card of rows inside a group's [`Group::block`]: a row's options,
/// opened under it (Microsoft's settings expander), on the surface a step
/// darker than the group's card. Never nested deeper than this.
pub fn inset<R>(ui: &mut Ui, theme: &Palette, add: impl FnOnce(&mut Group<'_>) -> R) -> R {
    egui::Frame::new()
        .fill(theme::rgb(theme.panel))
        .stroke(Stroke::new(1.0, theme::rgb(theme.border)))
        .corner_radius(egui::CornerRadius::same(theme::radius()))
        .inner_margin(theme::margin_xy(SPACE_MD, 0.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            super::cache::spacing_y(ui, 0.0);
            let mut group = Group { ui, theme, rows: 0 };
            add(&mut group)
        })
        .inner
}

/// The rows of one [`group`]'s card.
pub struct Group<'u> {
    ui: &'u mut Ui,
    theme: &'u Palette,
    rows: usize,
}

impl Group<'_> {
    /// The `Ui` the rows go in, for what a row needs beyond its control:
    /// a scroll, a focus request.
    pub fn ui(&mut self) -> &mut Ui {
        self.ui
    }

    /// One setting, its control in a column [`control_width`] wide.
    pub fn row<R>(&mut self, row: Row<'_>, control: impl FnOnce(&mut Ui) -> R) -> R {
        self.layout(row, control_width(), NARROW_SHARE, control).0
    }

    /// [`Self::row`], and the row's rect, for what answers to the row as a
    /// whole: a drag that reorders it, a drop onto it (D713).
    pub fn row_rect<R>(&mut self, row: Row<'_>, control: impl FnOnce(&mut Ui) -> R) -> (R, Rect) {
        self.layout(row, control_width(), NARROW_SHARE, control)
    }

    /// One setting whose control is a path field with buttons beside it
    /// (Browse, Open): a column [`WIDE`] times as wide, taking up to
    /// [`WIDE_SHARE`] of the row.
    pub fn wide_row<R>(&mut self, row: Row<'_>, control: impl FnOnce(&mut Ui) -> R) -> R {
        self.layout(row, control_width() * WIDE, WIDE_SHARE, control)
            .0
    }

    /// One on/off setting. A click on the switch or anywhere on the row
    /// flips `on`; the response says `changed()` when it did.
    pub fn toggle(&mut self, row: Row<'_>, on: &mut bool) -> Response {
        let theme = self.theme;
        let title = row.title;
        let (switch, rect) = self.layout(row, SWITCH.x, NARROW_SHARE, |ui| {
            toggle(ui, theme, on, title)
        });
        // Registered after the switch, so a pointer click lands here
        // wherever it is on the row; the switch still answers Space when
        // it has the focus. Not focusable itself: one tab stop per setting.
        let whole = self.ui.interact(
            rect,
            self.ui.scope_id().with(("setting-row", row.title)),
            Sense::CLICK,
        );
        let mut switch = switch;
        if whole.clicked() && row.enabled {
            *on = !*on;
            switch.mark_changed();
        }
        let whole = if whole.enabled() && row.enabled {
            whole.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            whole
        };
        switch.union(whole)
    }

    /// Content that is not one setting, the card's full width.
    pub fn block<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> R {
        self.divide();
        self.ui.add_space(theme::row_pad());
        let inner = self
            .ui
            .scope(|ui| {
                super::cache::spacing_y(ui, SPACE_XS);
                add(ui)
            })
            .inner;
        self.ui.add_space(theme::row_pad());
        self.rows += 1;
        inner
    }

    /// A hairline above every row but the first.
    fn divide(&mut self) {
        if self.rows == 0 {
            return;
        }
        let width = self.ui.available_width();
        let (rect, _) = self
            .ui
            .allocate_exact_size(Vec2::new(width, 1.0), Sense::hover());
        self.ui.painter().hline(
            rect.x_range(),
            rect.center().y,
            Stroke::new(1.0, theme::rgb(self.theme.border)),
        );
    }

    /// Lays one row out; returns the control's result and the row's rect.
    fn layout<R>(
        &mut self,
        row: Row<'_>,
        control_width: f32,
        share: f32,
        control: impl FnOnce(&mut Ui) -> R,
    ) -> (R, Rect) {
        self.divide();
        #[cfg(test)]
        ROWS.with_borrow_mut(|rows| rows.push(row.title.to_string()));
        let theme = self.theme;
        let ui = &mut *self.ui;
        // Painted behind the row once its size is known.
        let backdrop = ui.painter().add(egui::Shape::Noop);
        let top = ui.cursor().top();
        ui.add_space(theme::row_pad());
        let width = ui.available_width();
        let inner = ui.add_enabled_ui(row.enabled, |ui| {
            Self::arrange(
                ui,
                theme,
                &row,
                width,
                control_width.min(width * share),
                control,
            )
        });
        let inner = inner.inner;
        ui.add_space(theme::row_pad());
        let rect = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top().max(top));
        let lit = flash(ui, row.title, rect);
        if lit > 0.0 {
            let alpha = (lit * 60.0).round().clamp(0.0, 255.0) as u8;
            ui.painter().set(
                backdrop,
                egui::Shape::rect_filled(
                    rect.expand2(Vec2::new(SPACE_MD, 0.0)),
                    egui::CornerRadius::ZERO,
                    theme::translucent(theme.accent, alpha),
                ),
            );
        }
        self.rows += 1;
        (inner, rect)
    }

    /// Places a row's words and control in `width`: side by side, or the
    /// control under the words when the row is narrow.
    fn arrange<R>(
        ui: &mut Ui,
        theme: &Palette,
        row: &Row<'_>,
        width: f32,
        control_width: f32,
        control: impl FnOnce(&mut Ui) -> R,
    ) -> R {
        if width < STACK_BELOW || row.stacked {
            ui.scope(|ui| {
                ui.set_width(width);
                row.show(ui, theme);
            });
            ui.add_space(SPACE_SM);
            // The controls are added right to left, as beside the words: a
            // narrow window must not put Unload where Open was (D1154).
            let layout = Layout::right_to_left(Align::Center).with_main_wrap(true);
            ui.allocate_ui_with_layout(Vec2::new(width, 0.0), layout, |ui| {
                super::cache::spacing(ui, Vec2::new(SPACE_SM, SPACE_XS), None);
                control(ui)
            })
            .inner
        } else {
            // The words get the row's width less the control's own width, not
            // less its whole column: a single button leaves the rest to the
            // description. The width is last frame's, drawn (the first frame
            // reserves the column); the gap is at least the scale's largest
            // step.
            let key = ui.scope_id().with(("row-control-width", row.title));
            let measured = ui
                .ctx()
                .data(|data| data.get_temp::<f32>(key))
                .unwrap_or(control_width);
            // A control that spills left of its column (a field wider than
            // the column) is counted whole, so the words stop short of it.
            let used = measured.clamp(0.0, width * MOST_FOR_CONTROL);
            let text_width = width - used - SPACE_LG;
            let left = ui.cursor().min.x;
            ui.horizontal_top(|ui| {
                super::cache::spacing_x(ui, 0.0);
                let text = ui
                    .allocate_ui_with_layout(
                        Vec2::new(text_width, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(text_width);
                            row.show(ui, theme);
                        },
                    )
                    .response
                    .rect;
                // At least a button's height, so a lone label or chip in the
                // column centres on the same line as the buttons beside it.
                let height = text
                    .height()
                    .max(ui.spacing().interact_size.y)
                    .max(widgets::BUTTON_HEIGHT);
                let column = Rect::from_min_size(
                    egui::pos2(left + width - control_width, ui.cursor().min.y),
                    Vec2::new(control_width, height),
                );
                let drawn = ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(column)
                        // Wrapping: controls wider than the column take a
                        // second line inside it rather than spilling left
                        // over the words.
                        .layout(Layout::right_to_left(Align::Center).with_main_wrap(true)),
                    |ui| {
                        super::cache::spacing(ui, Vec2::new(SPACE_SM, SPACE_XS), None);
                        control(ui)
                    },
                );
                let used_now = column.right() - drawn.response.rect.left();
                if (used_now - measured).abs() > 0.5 {
                    ui.ctx().data_mut(|data| data.insert_temp(key, used_now));
                    ui.ctx().request_repaint();
                }
                ui.allocate_rect(
                    Rect::from_min_size(
                        column.min,
                        Vec2::new(control_width, height.max(drawn.response.rect.height())),
                    ),
                    Sense::hover(),
                );
                drawn.inner
            })
            .inner
        }
    }
}

/// An on/off switch: a track that fills with the accent when on and a knob
/// that slides across. Flips `on` when clicked, or on Space or Enter when
/// it has the focus.
pub fn toggle(ui: &mut Ui, theme: &Palette, on: &mut bool, name: &str) -> Response {
    let _ = theme; // Colours reach the widget through the M3 theme (D710).
    let switch = widgets::in_view(
        ui.add(
            egui_material3::MaterialSwitch::new(on)
                .dense(true)
                .accessible_label(name),
        ),
    );
    // A switch in a disabled row is not a hand's to press.
    if ui.is_enabled() {
        switch.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        switch
    }
}

/// A single-line text field `width` wide: outlined, with room inside, and
/// a placeholder fainter than any value so an empty field never reads as a
/// filled one (UI review S3). `name` is what a screen reader calls it: the
/// placeholder is an example or an instruction, and is no name.
pub fn field(
    ui: &mut Ui,
    theme: &Palette,
    name: impl std::fmt::Display,
    text: &mut String,
    hint: &str,
    width: f32,
) -> Response {
    /// How much of its strength an empty, unfocused field is drawn at: the
    /// M3 placeholder is as bright as a label, so an example path read as a
    /// chosen value beside a disabled Open or Add button.
    const EMPTY_OPACITY: f32 = 0.72;
    let _ = theme; // Colours reach the widget through the M3 theme (D710).
    let edit_id = ui.next_auto_id().with(("form-field", hint));
    let resting = text.is_empty() && !ui.memory(|memory| memory.has_focus(edit_id));
    // Set and restored by hand: a scope per field is a child `Ui` (and its
    // allocations) on a page of a dozen fields, every frame.
    let before = ui.opacity();
    if resting {
        ui.set_opacity(before * EMPTY_OPACITY);
    }
    let response = widgets::in_view(
        ui.add(
            egui_material3::MaterialInput::outlined(text)
                .placeholder(hint)
                .edit_id(edit_id)
                .width(width),
        ),
    );
    ui.set_opacity(before);
    widgets::name_control(ui, edit_id, name);
    response
}

/// Whether `field` just gave up focus because Escape was pressed: the edit
/// is abandoned, not committed.
pub fn escaped(ui: &Ui, field: &Response) -> bool {
    field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Escape))
}

/// A settings slider (U-27): the Controls pane's value bar, so a number
/// that is set in Settings reads and drags as one set on a scene. It fills
/// the control column up to [`SLIDER_WIDTH`]; the number sits in the bar
/// and a click that is not a drag types one. `default` is where a double
/// click goes; `unit` follows the number (`"%"`) and `places` is how many
/// digits it shows. `name` is the row's title,
/// for AccessKit and the bar's id.
pub fn slider(
    ui: &mut Ui,
    theme: &Palette,
    name: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default: f32,
    (unit, places): (&'static str, usize),
) -> Response {
    let spec = controls::Bar {
        label: name,
        min: *range.start(),
        max: *range.end(),
        default,
        output: None,
        live: None,
        unit,
        tag: None,
        mark: None,
        height: controls::Scale::Panel.bar_height(theme::density()),
        places: Some(places),
        bare: true,
        square: false,
    };
    let width = ui.available_width().min(SLIDER_WIDTH);
    // A row may round what it keeps, and a slow drag moves less than that in
    // a frame: the exact place is kept here while the drag goes on, or each
    // frame would round it back to where it started.
    let exact_id = ui.scope_id().with(("exact", name));
    let coarse = 10.0_f32.powi(-(places as i32));
    let mut exact = ui
        .data(|data| data.get_temp::<f32>(exact_id))
        .filter(|exact| (exact - *value).abs() <= coarse)
        .unwrap_or(*value);
    let (response, _) = ui
        .allocate_ui(egui::vec2(width, spec.height), |ui| {
            controls::bar(ui, theme, ("settings slider", name), &spec, &mut exact)
        })
        .inner;
    if response.changed() {
        *value = exact;
    }
    ui.data_mut(|data| {
        if response.dragged() {
            data.insert_temp(exact_id, exact);
        } else {
            data.remove::<f32>(exact_id);
        }
    });
    response
}

/// The widest a settings slider grows, as wide as the dropdowns beside it.
pub const SLIDER_WIDTH: f32 = 220.0;

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn texts(pass: &crate::ui::testing::Pass) -> Vec<(String, Rect)> {
        pass.shapes
            .iter()
            .filter_map(|clipped| {
                let egui::Shape::Text(text) = &clipped.shape else {
                    return None;
                };
                Some((
                    text.galley.text().to_string(),
                    clipped.shape.visual_bounding_rect(),
                ))
            })
            .collect()
    }

    fn find(drawn: &[(String, Rect)], text: &str) -> Result<Rect> {
        drawn
            .iter()
            .find(|(drawn, _)| drawn == text)
            .map(|(_, rect)| *rect)
            .ok_or_else(|| anyhow::anyhow!("no {text:?} in {drawn:?}"))
    }

    fn one_row(ctx: &egui::Context, width: f32, on: &mut bool) -> crate::ui::testing::Pass {
        let theme = crate::palette::fallback().clone();
        crate::ui::testing::run(
            ctx,
            crate::ui::testing::input(Vec2::new(width, 400.0), Vec::new()),
            |ui| {
                group(ui, &theme, "Heading", |group| {
                    group.toggle(
                        Row::new("Switch title").description("What the switch does."),
                        on,
                    );
                    group.row(Row::new("Field title"), |ui| {
                        ui.label("CONTROL");
                    });
                });
            },
        )
    }

    #[test]
    fn a_status_that_only_repeats_its_switch_paints_no_pill() -> Result<()> {
        let theme = crate::palette::fallback().clone();
        for word in ["On", "Off", "Shown", "Hidden"] {
            let row = Row::new("Remote").status(Icon::Check, word, theme.success);
            assert!(row.status.is_none(), "{word:?} says what the switch says");
        }
        for word in ["Starting", "Waiting", "Listening on 0.0.0.0:9000"] {
            let row = Row::new("OSC").status(Icon::Info, word, theme.text_muted);
            assert!(row.status.is_some(), "{word:?} says something new");
        }
        // And on the page: a plain on/off row's words hold no chip text.
        let ctx = egui::Context::default();
        let pass = crate::ui::testing::run(
            &ctx,
            crate::ui::testing::input(Vec2::new(700.0, 400.0), Vec::new()),
            |ui| {
                group(ui, &theme, "Heading", |group| {
                    group.toggle(
                        Row::new("Switch title").status(Icon::Check, "On", theme.success),
                        &mut true,
                    );
                });
            },
        );
        let drawn = texts(&pass);
        assert!(
            drawn.iter().all(|(text, _)| text != "On"),
            "no pill saying On: {drawn:?}"
        );
        Ok(())
    }

    #[test]
    fn a_settings_sliders_fill_reaches_its_marker() -> Result<()> {
        let theme = crate::palette::fallback().clone();
        let ctx = egui::Context::default();
        let mut value = 25.0_f32;
        let mut bar = Rect::NOTHING;
        let pass = crate::ui::testing::run(
            &ctx,
            crate::ui::testing::input(Vec2::new(500.0, 200.0), Vec::new()),
            |ui| {
                bar = slider(ui, &theme, "Size", &mut value, 0.0..=100.0, 100.0, ("%", 0)).rect;
            },
        );
        let rects: Vec<&egui::epaint::RectShape> = pass
            .shapes
            .iter()
            .filter_map(|clipped| {
                if let egui::Shape::Rect(rect) = &clipped.shape {
                    Some(rect)
                } else {
                    None
                }
            })
            .collect();
        let fills: Vec<Rect> = rects
            .iter()
            .filter(|rect| rect.fill == theme::rgb(theme.accent_soft))
            .map(|rect| rect.rect)
            .collect();
        let markers: Vec<Rect> = rects
            .iter()
            .filter(|rect| rect.fill == theme::rgb(theme.accent) && rect.rect.width() < 4.0)
            .map(|rect| rect.rect)
            .collect();
        let fill = fills
            .first()
            .ok_or_else(|| anyhow::anyhow!("no fill in {fills:?}"))?;
        let marker = markers
            .first()
            .ok_or_else(|| anyhow::anyhow!("no marker in {markers:?}"))?;
        assert!(
            (fill.right() - marker.center().x).abs() < 0.6,
            "the fill ends at the marker: {fill:?} {marker:?}"
        );
        let want = bar.left() + bar.width() * 0.25;
        assert!(
            (fill.right() - want).abs() < 0.6,
            "a quarter of the way along the bar: {fill:?} {bar:?}"
        );
        assert!(
            bar.width() <= SLIDER_WIDTH + 0.5,
            "the bar is as wide as a dropdown, no wider: {bar:?}"
        );
        Ok(())
    }

    #[test]
    fn a_wide_row_puts_its_control_right_of_its_words() -> Result<()> {
        let ctx = egui::Context::default();
        let pass = one_row(&ctx, 700.0, &mut false);
        let drawn = texts(&pass);
        let title = find(&drawn, "Field title")?;
        let control = find(&drawn, "CONTROL")?;
        assert!(
            control.left() > title.right() + SPACE_LG,
            "the control sits in its own column to the right: {title:?} {control:?}"
        );
        assert!(
            control.center().y < title.top() + widgets::BUTTON_HEIGHT,
            "and level with the title, not below it: {title:?} {control:?}"
        );
        Ok(())
    }

    #[test]
    fn a_narrow_row_puts_its_control_under_its_words() -> Result<()> {
        let ctx = egui::Context::default();
        let pass = one_row(&ctx, STACK_BELOW - 40.0, &mut false);
        let drawn = texts(&pass);
        let title = find(&drawn, "Field title")?;
        let control = find(&drawn, "CONTROL")?;
        assert!(
            control.top() >= title.bottom(),
            "the control drops below the title: {title:?} {control:?}"
        );
        Ok(())
    }

    #[test]
    fn a_click_on_a_toggle_rows_words_flips_it() -> Result<()> {
        let ctx = egui::Context::default();
        let mut on = false;
        let drawn = texts(&one_row(&ctx, 700.0, &mut on));
        let at = find(&drawn, "What the switch does.")?.center();
        let theme = crate::palette::fallback().clone();
        let mut changed = false;
        for events in [
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ] {
            crate::ui::testing::run(
                &ctx,
                crate::ui::testing::input(Vec2::new(700.0, 400.0), events),
                |ui| {
                    group(ui, &theme, "Heading", |group| {
                        changed |= group
                            .toggle(
                                Row::new("Switch title").description("What the switch does."),
                                &mut on,
                            )
                            .changed();
                    });
                },
            );
        }
        assert!(on, "a click on the description flips the switch");
        assert!(changed, "and the response says so");
        Ok(())
    }

    /// Drags a settings slider of 0 to 100, kept in whole numbers as its row
    /// keeps it, `steps` times by `by` points. Returns where it ends, how
    /// often it said it changed, and whether it did after the release.
    fn drag_slider(steps: usize, by: f32) -> (f32, usize, bool) {
        let ctx = egui::Context::default();
        let theme = crate::palette::fallback().clone();
        let mut kept = 50.0_f32;
        let mut changes = 0;
        let mut rect = Rect::NOTHING;
        let mut pass = |events: Vec<egui::Event>| {
            let mut changed = false;
            crate::ui::testing::run(
                &ctx,
                crate::ui::testing::input(Vec2::new(400.0, 200.0), events),
                |ui| {
                    let mut value = kept;
                    let slider = slider(ui, &theme, "Size", &mut value, 0.0..=100.0, 50.0, ("", 0));
                    rect = slider.rect;
                    if slider.changed() {
                        kept = value.round();
                        changed = true;
                    }
                },
            );
            (kept, changed, rect)
        };
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut at = pass(Vec::new()).2.center();
        pass(vec![egui::Event::PointerMoved(at), press(at, true)]);
        for _ in 0..steps {
            at.x += by;
            changes += usize::from(pass(vec![egui::Event::PointerMoved(at)]).1);
        }
        pass(vec![press(at, false)]);
        let (kept, late, _) = pass(Vec::new());
        (kept, changes, late)
    }

    #[test]
    fn a_dragged_slider_says_it_changed_so_its_row_keeps_the_value() {
        let (kept, changes, late) = drag_slider(4, 20.0);
        assert!(kept > 75.0, "80 of 220 points to the right: {kept}");
        assert!(changes > 0, "or the row never hears of it");
        assert!(!late, "and not once it is let go");
    }

    #[test]
    fn a_slow_drag_gets_as_far_as_a_quick_one() {
        // Each step is under half of a whole number, and the row rounds.
        let (kept, ..) = drag_slider(80, 1.0);
        assert!((80.0..=90.0).contains(&kept), "80 single points: {kept}");
    }

    /// The cursor a toggle row asks for with the pointer over it.
    fn cursor_over_toggle(enabled: bool) -> egui::CursorIcon {
        let ctx = egui::Context::default();
        let theme = crate::palette::fallback().clone();
        let mut on = false;
        let mut cursor = egui::CursorIcon::Default;
        let mut frame = |events: Vec<egui::Event>| {
            crate::ui::testing::run(
                &ctx,
                crate::ui::testing::input(Vec2::new(700.0, 400.0), events),
                |ui| {
                    group(ui, &theme, "Heading", |group| {
                        group.toggle(Row::new("Switch title").enabled(enabled), &mut on);
                    });
                    cursor = ui.ctx().output(|output| output.cursor_icon);
                },
            )
        };
        // Lay the row out, then put the pointer on its words.
        let pass = frame(Vec::new());
        let at = texts(&pass)
            .iter()
            .find(|(text, _)| text == "Switch title")
            .map(|(_, rect)| rect.center())
            .unwrap_or_default();
        frame(vec![egui::Event::PointerMoved(at)]);
        frame(Vec::new());
        cursor
    }

    #[test]
    fn a_disabled_toggle_row_shows_no_pointing_hand() {
        assert_eq!(
            cursor_over_toggle(true),
            egui::CursorIcon::PointingHand,
            "an enabled row invites a click"
        );
        assert_ne!(
            cursor_over_toggle(false),
            egui::CursorIcon::PointingHand,
            "a disabled row does not"
        );
    }
}

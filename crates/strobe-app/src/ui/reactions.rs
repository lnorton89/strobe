// ============================================================================
// Module:       strobe_app::ui::reactions
// Description:  What a control reacts to, in words, and the editor under its
//               row that sets it: the source, attack, release and amount.
//
// Dependencies: egui; strobe-scene (ControlBank, react); super::{controls,
//               theme, widgets, cache}
// ============================================================================

//! Setting a control's reaction (D1224).
//!
//! A row's menu says "React to the music". Choosing it gives the control a
//! reaction that is seen at once (each bass hit, half the range) and opens
//! this editor under the row, so the row stays in sight, moving, while its
//! numbers are set, and can still be dragged. The editor is one card that
//! says what the control reacts to and what it moves with (D1359), with a
//! small drawing of the movement and where it is now, and under it
//! only the settings that choice has. Everything in it is a cell in the
//! controls' own grammar ([`super::controls`]), as many to a line as fit.
//!
//! One editor is open at a time. It writes the bank directly, as a row
//! does; opening, closing and stopping go through [`Ask`], which the
//! Controls pane answers once the rows are drawn.

use super::controls::{self, Bar, Scale};
use super::theme::{self, SPACE_SM, SPACE_XS};
use super::widgets;
use crate::icon::Icon;
use crate::palette::Palette;
use egui::Ui;
use strobe_scene::control::react::{
    Axes, Band, Curve, Event, FASTEST, Follow, MAX_ATTACK, MAX_RELEASE, Rate, SLOWEST, Shape,
    Source, Steps,
};
use strobe_scene::control::{ControlBank, ControlKind, Reaction};

/// What a row or the editor asked of a control's reaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Set it: the control starts reacting if it did not.
    Open {
        /// The control, by its bank's index.
        index: usize,
        /// Asked from the keyboard, which the editor then takes.
        by_key: bool,
    },
    /// Close the editor.
    Close,
    /// Stop reacting.
    Stop(usize),
}

/// Whose reaction the editor is open for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Editing {
    /// The bank it is in, told by its definitions: another scene's control
    /// at the same index is not it.
    bank: usize,
    index: usize,
    /// Opened this frame or not drawn yet: it scrolls into sight, and a
    /// folded group it is in opens.
    fresh: bool,
    /// Its first choice takes the keyboard when it is drawn.
    by_key: bool,
}

impl Editing {
    /// The index it is open for in `bank`, if it is there.
    pub fn index_in(editing: Option<Self>, bank: Option<&ControlBank>) -> Option<usize> {
        let editing = editing?;
        let bank = bank?;
        (editing.bank == identity(bank) && bank.reaction(editing.index).is_some())
            .then_some(editing.index)
    }

    /// Whether it waits to be drawn for the first time.
    pub fn is_fresh(&self) -> bool {
        self.fresh
    }
}

/// Which bank this is, for as long as its scene is loaded.
fn identity(bank: &ControlBank) -> usize {
    bank.defs().as_ptr() as usize
}

/// Answers what was asked of `bank`'s reactions this frame.
pub fn answer(ask: Option<Ask>, bank: &mut ControlBank, editing: &mut Option<Editing>) {
    match ask {
        None => {}
        Some(Ask::Close) => *editing = None,
        Some(Ask::Stop(index)) => {
            bank.clear_reaction(index);
            if editing.is_some_and(|at| at.bank == identity(bank) && at.index == index) {
                *editing = None;
            }
        }
        Some(Ask::Open { index, by_key }) => {
            if bank.reaction(index).is_none() {
                let defs = bank.shared_defs();
                let target = bank.target(index).copied().unwrap_or_default();
                if let Some(def) = defs.get(index) {
                    bank.set_reaction(index, Reaction::new(FIRST, def, &target));
                }
            }
            *editing = Some(Editing {
                bank: identity(bank),
                index,
                fresh: true,
                by_key,
            });
        }
    }
}

/// What a control starts by reacting to: the thing every room has.
const FIRST: Source = Source::Band {
    band: Band::Bass,
    follow: Follow::Hits,
};

/// The row's mark: one word for the source.
pub fn tag(reaction: &Reaction) -> &'static str {
    match reaction.source {
        Source::Band { band, .. } => band_name(band),
        Source::Event { event } => event_name(event),
        Source::Lfo { .. } => "LFO",
    }
}

const fn band_name(band: Band) -> &'static str {
    match band {
        Band::All => "All",
        Band::Bass => "Bass",
        Band::Mid => "Mid",
        Band::MidHigh => "Mid-high",
        Band::High => "High",
        Band::Window => "Window",
    }
}

const fn event_name(event: Event) -> &'static str {
    match event {
        Event::Beat => "Beat",
        Event::Downbeat => "Downbeat",
        Event::Drop => "Drop",
        Event::Breakdown => "Breakdown",
        Event::Song => "New song",
    }
}

const fn shape_name(shape: Shape) -> &'static str {
    match shape {
        Shape::Sine => "Sine",
        Shape::Triangle => "Triangle",
        Shape::RampUp => "Ramp up",
        Shape::Exponential => "Exponential",
        Shape::Logarithmic => "Logarithmic",
        Shape::RampDown => "Ramp down",
        Shape::Square => "Square",
        Shape::Steps => "Random steps",
        Shape::Drift => "Random drift",
    }
}

/// The speeds an LFO in time with the music is offered, in beats. The
/// shortest is a beat: the model holds one to [`FASTEST`] turns a second,
/// and half a beat is over that from 90 BPM up.
const BEATS: [(f32, &str); 7] = [
    (1.0, "1 beat"),
    (2.0, "2 beats"),
    (4.0, "1 bar"),
    (8.0, "2 bars"),
    (16.0, "4 bars"),
    (32.0, "8 bars"),
    (64.0, "16 bars"),
];

/// The speed that is set by hand, after [`BEATS`].
const FREE: &str = "Free";

/// What `reaction` does, as a tooltip and a screen reader say it.
pub fn sentence(reaction: &Reaction) -> String {
    let to = match reaction.source {
        Source::Band { band, follow } => {
            let what = match band {
                Band::All => "the whole sound",
                Band::Bass => "the bass",
                Band::Mid => "the mids",
                Band::MidHigh => "the upper mids",
                Band::High => "the highs",
                Band::Window => "the frequency window",
            };
            match follow {
                Follow::Hits => format!("each hit in {what}"),
                Follow::Level => {
                    let verb = match band {
                        Band::All | Band::Bass | Band::Window => "is",
                        Band::Mid | Band::MidHigh | Band::High => "are",
                    };
                    format!("how loud {what} {verb}")
                }
            }
        }
        Source::Event { event } => match event {
            Event::Beat => "every beat".to_string(),
            Event::Downbeat => "the first beat of every bar".to_string(),
            Event::Drop => "every drop".to_string(),
            Event::Breakdown => "every breakdown".to_string(),
            Event::Song => "every new song".to_string(),
        },
        Source::Lfo { shape, rate, .. } => {
            let speed = match rate {
                Rate::Beats(beats) => BEATS
                    .iter()
                    .find(|(b, _)| (b - beats).abs() < f32::EPSILON)
                    .map_or_else(
                        || format!("once in {beats} beats"),
                        |(_, name)| format!("once in {name}"),
                    ),
                Rate::Hz(hz) => format!("{hz:.2} times a second"),
            };
            format!("an LFO ({}, {speed})", shape_name(shape).to_lowercase())
        }
    };
    let percent = reaction.amount * 100.0;
    match reaction.step {
        Some(Steps { shape, count }) => format!(
            "Steps along {} {} on {to}, {count} to a turn, {percent:+.0}%",
            if shape == Shape::Exponential {
                "an"
            } else {
                "a"
            },
            step_name(shape).to_lowercase()
        ),
        None => format!("Reacts to {to}, {percent:+.0}%"),
    }
}

/// The control's editor, under its row, when `extras` say it is open.
/// Returns what it asked.
pub fn editor(
    ui: &mut Ui,
    theme: &Palette,
    bank: &mut ControlBank,
    index: usize,
    editing: &mut Option<Editing>,
    scale: Scale,
) -> Option<Ask> {
    let mut reaction = *bank.reaction(index)?;
    let before = reaction;
    let defs = bank.shared_defs();
    let def = defs.get(index)?;
    let name = super::cache::display_name(&def.name);
    let fresh = editing.is_some_and(|at| at.fresh);
    let by_key = editing.is_some_and(|at| at.by_key);
    let mut ask = None;
    let mut tried = false;
    let frame = egui::Frame::new()
        .fill(theme::rgb(theme.panel))
        .stroke(egui::Stroke::new(1.0, theme::rgb(theme.accent)))
        .corner_radius(egui::CornerRadius::same(theme::radius()))
        .inner_margin(theme::margin_xy(SPACE_SM, SPACE_SM));
    let drawn = frame.show(ui, |ui| {
        ui.push_id(("reaction", index), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = SPACE_XS;
            let whole = (wraps(&def.name), whole_turn(bank, &def.name));
            let now = Now {
                value: bank.reaction_value(index).unwrap_or(0.0),
                place: bank.reaction_place(index).unwrap_or(0.0),
            };
            let kind = def.kind;
            sentence_line(ui, theme, &mut reaction, (kind, whole, now), by_key, scale);
            let target = bank.target(index).copied().unwrap_or_default();
            let mut usual = Reaction::new(reaction.source, def, &target).amount;
            if reaction.step.is_some_and(Steps::wraps) {
                usual = whole.1;
            }
            let settings = settings(kind, &reaction);
            cells(ui, &settings, |ui, setting| {
                setting_cell(ui, theme, &mut reaction, *setting, (usual, whole.1), scale);
            });
            if let Some(note) = note(def.kind, &reaction) {
                ui.label(
                    egui::RichText::new(note)
                        .small()
                        .color(theme::rgb(theme.text_muted)),
                );
            }
            ui.horizontal(|ui| {
                if widgets::button(ui, theme, None, "Stop reacting")
                    .on_hover_text("The control goes back to your value")
                    .clicked()
                {
                    ask = Some(Ask::Stop(index));
                }
                if (matches!(reaction.source, Source::Event { .. }) || reaction.step.is_some())
                    && widgets::button(ui, theme, Some(Icon::Play), "Try it")
                        .on_hover_text("Play the reaction once now, without waiting for the music")
                        .clicked()
                {
                    tried = true;
                }
                if widgets::text_button(ui, None, "Done")
                    .on_hover_text("Close this; the control goes on reacting")
                    .clicked()
                {
                    ask = Some(Ask::Close);
                }
            });
        });
    });
    ui.ctx().accesskit_node_builder(drawn.response.id, |node| {
        node.set_role(egui::accesskit::Role::Group);
        node.set_label(format!("What {name} reacts to"));
    });
    if fresh {
        // With the row it belongs to: the one is set by watching the other.
        let mut sight = drawn.response.rect;
        sight.min.y -= scale.bar_height(theme::density()) + SPACE_SM;
        ui.scroll_to_rect(sight, None);
        if let Some(editing) = editing.as_mut() {
            editing.fresh = false;
            editing.by_key = false;
        }
    }
    if reaction != before {
        bank.set_reaction(index, reaction);
        // Another source has other rows; show them all again.
        if (std::mem::discriminant(&reaction.source) != std::mem::discriminant(&before.source)
            || reaction.step.is_some() != before.step.is_some())
            && let Some(editing) = editing.as_mut()
        {
            editing.fresh = true;
        }
    }
    if tried {
        bank.try_reaction(index);
    }
    ask
}

/// The least width a cell of the card is readable at, in points: a list's
/// name beside its longest option, "Random steps".
const CELL: f32 = 232.0;

/// The drawing's width, in points.
const DRAWING: f32 = 88.0;

/// What sets a reaction off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    Lfo,
    Band(Band),
    Event(Event),
}

impl When {
    fn of(source: Source) -> Self {
        match source {
            Source::Lfo { .. } => Self::Lfo,
            Source::Band { band, .. } => Self::Band(band),
            Source::Event { event } => Self::Event(event),
        }
    }

    /// Every one, in the order offered: the bands, the events, the LFO, as
    /// before they were one list (D1372).
    fn all() -> Vec<Self> {
        Band::ALL
            .into_iter()
            .map(Self::Band)
            .chain(Event::ALL.into_iter().map(Self::Event))
            .chain(std::iter::once(Self::Lfo))
            .collect()
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Lfo => "LFO",
            Self::Band(band) => band_name(band),
            Self::Event(event) => event_name(event),
        }
    }
}

/// What a reaction does when it is set off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
    /// Moves and comes back.
    FallBack,
    /// Goes one step further and stays.
    StepAlong,
    /// Is as far as the band is loud.
    Follow,
    /// An LFO away from the operator's value and back.
    OneWay,
    /// An LFO to both sides of it.
    BothWays,
}

impl Does {
    fn of(reaction: &Reaction) -> Self {
        match reaction.source {
            Source::Lfo { both: true, .. } => Self::BothWays,
            Source::Lfo { both: false, .. } => Self::OneWay,
            Source::Band {
                follow: Follow::Level,
                ..
            } => Self::Follow,
            Source::Band {
                follow: Follow::Hits,
                ..
            }
            | Source::Event { .. } => {
                if reaction.step.is_some() {
                    Self::StepAlong
                } else {
                    Self::FallBack
                }
            }
        }
    }

    /// What `reaction` can be made to do to a control of `kind`. Stepping along
    /// is for one that `wraps` (D1372), and stays offered where it is in use.
    fn offered(reaction: &Reaction, kind: ControlKind, wraps: bool) -> Vec<Self> {
        let mut all = match reaction.source {
            Source::Band { .. } => vec![Self::FallBack, Self::Follow, Self::StepAlong],
            Source::Event { .. } => vec![Self::FallBack, Self::StepAlong],
            Source::Lfo { .. } => vec![Self::OneWay, Self::BothWays],
        };
        if reaction.step.is_none() && !(wraps && can_step(kind)) {
            all.retain(|does| *does != Self::StepAlong);
        }
        all
    }

    const fn name(self) -> &'static str {
        match self {
            Self::FallBack => "Each hit",
            Self::StepAlong => "Step along",
            Self::Follow => "Loudness",
            Self::OneWay => "One way",
            Self::BothWays => "Both ways",
        }
    }
}

/// Where a reaction has got to, for its drawing.
#[derive(Debug, Clone, Copy)]
struct Now {
    value: f32,
    place: f32,
}

/// The card's first line: when, what it does, and what that looks like.
fn sentence_line(
    ui: &mut Ui,
    theme: &Palette,
    reaction: &mut Reaction,
    (kind, whole, now): (ControlKind, (bool, f32), Now),
    by_key: bool,
    scale: Scale,
) {
    if by_key {
        controls::focus_next_choice(ui);
    }
    #[derive(Clone, Copy)]
    enum Part {
        When,
        Does,
    }
    let height = scale.bar_height(theme::density());
    let draw = |ui: &mut Ui, part: &Part, reaction: &mut Reaction| match part {
        Part::When => when_cell(ui, theme, reaction, scale),
        Part::Does => does_cell(ui, theme, reaction, (kind, whole), scale),
    };
    let shown = !falls_back(reaction) || bends(kind, reaction);
    let room = ui.available_width() - DRAWING - SPACE_XS;
    let beside = shown && room >= CELL;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = SPACE_XS;
        let width = if beside { room } else { ui.available_width() };
        let lines = ui
            .allocate_ui_with_layout(
                egui::vec2(width, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(width);
                    cells(ui, &[Part::When, Part::Does], |ui, part| {
                        draw(ui, part, reaction);
                    });
                },
            )
            .response
            .rect
            .height();
        if beside {
            let size = egui::vec2(ui.available_width(), lines.max(height));
            drawing(ui, theme, reaction, (kind, now, whole.1), size);
        }
    });
    if shown && !beside {
        drawing(
            ui,
            theme,
            reaction,
            (kind, now, whole.1),
            egui::vec2(ui.available_width(), height),
        );
    }
}

/// What sets it off: everything there is, in one list.
fn when_cell(ui: &mut Ui, theme: &Palette, reaction: &mut Reaction, scale: Scale) {
    let all = When::all();
    let names: Vec<&str> = all.iter().map(|when| when.name()).collect();
    let now = When::of(reaction.source);
    let picked = pick(
        ui,
        theme,
        (
            "React to",
            "A band of the sound, something that happens in the music, or an LFO, which is a \
             steady movement of its own. The bands are the same the scenes hear, after \
             Reactivity and the audio delay; Window is your own, set in Settings, Audio. Bars \
             start where the music's do once Strobe is sure of them, and on every fourth beat \
             until then",
        ),
        &names,
        all.iter().position(|when| *when == now),
        scale,
    );
    match picked.and_then(|at| all.get(at)) {
        Some(When::Band(band)) => {
            if let Source::Band { band: heard, .. } = &mut reaction.source {
                *heard = *band;
            } else {
                become_source(
                    reaction,
                    Source::Band {
                        band: *band,
                        follow: Follow::Hits,
                    },
                );
            }
        }
        Some(When::Event(event)) => become_source(reaction, Source::Event { event: *event }),
        Some(When::Lfo) if now != When::Lfo => become_source(
            reaction,
            Source::Lfo {
                shape: Shape::Sine,
                rate: Rate::Beats(4.0),
                both: false,
            },
        ),
        Some(When::Lfo) | None => {}
    }
}

fn does_cell(
    ui: &mut Ui,
    theme: &Palette,
    reaction: &mut Reaction,
    (kind, (hue, whole)): (ControlKind, (bool, f32)),
    scale: Scale,
) {
    let all = Does::offered(reaction, kind, hue);
    let names: Vec<&str> = all.iter().map(|does| does.name()).collect();
    let now = Does::of(reaction);
    let words = if matches!(reaction.source, Source::Lfo { .. }) {
        (
            "Swings",
            "Away from your value and back, or to both sides of it",
        )
    } else {
        (
            "Moves with",
            "Each hit in the band, or how loud the band is. Step along pushes it one step \
             further each time, and it stays there",
        )
    };
    let Some(does) = pick(
        ui,
        theme,
        words,
        &names,
        all.iter().position(|does| *does == now),
        scale,
    )
    .and_then(|at| all.get(at).copied()) else {
        return;
    };
    // A band's hits, or the event as it was.
    let moment = match reaction.source {
        Source::Band { band, .. } => Source::Band {
            band,
            follow: Follow::Hits,
        },
        Source::Event { .. } | Source::Lfo { .. } => reaction.source,
    };
    match does {
        Does::FallBack => {
            reaction.step = None;
            become_source(reaction, moment);
        }
        Does::StepAlong => {
            reaction.source = moment;
            reaction.attack = STEP_TIME;
            // A hue is the one thing known to look the same at both ends.
            let shape = if hue {
                reaction.amount = whole;
                Shape::RampUp
            } else {
                Shape::Triangle
            };
            reaction.step = Some(Steps { shape, count: 16 });
        }
        Does::Follow => {
            if let Source::Band { band, .. } = reaction.source {
                become_source(
                    reaction,
                    Source::Band {
                        band,
                        follow: Follow::Level,
                    },
                );
            }
        }
        Does::OneWay | Does::BothWays => {
            if let Source::Lfo { both, .. } = &mut reaction.source {
                *both = does == Does::BothWays;
            }
        }
    }
}

/// One setting of the card, a cell each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Setting {
    /// What is stepped along.
    Along,
    /// How many steps make a turn.
    Steps,
    /// How long a step takes.
    Glide,
    /// An LFO's shape.
    Shape,
    /// An LFO's speed in beats, or free.
    Turn,
    /// A free LFO's speed.
    Speed,
    Attack,
    Release,
    /// Which way a pad is moved.
    Direction,
    Amount,
    /// How small a hit presses a button.
    Sensitivity,
}

/// The settings `reaction` has a use for on a control of `kind`.
fn settings(kind: ControlKind, reaction: &Reaction) -> Vec<Setting> {
    let mut all = Vec::new();
    if let Source::Lfo { rate, .. } = reaction.source {
        all.extend([Setting::Shape, Setting::Turn]);
        if matches!(rate, Rate::Hz(_)) {
            all.push(Setting::Speed);
        }
    }
    if matches!(kind, ControlKind::Bang(_)) {
        if matches!(reaction.source, Source::Band { .. }) {
            all.push(Setting::Sensitivity);
        }
        return all;
    }
    if reaction.step.is_some() {
        all.extend([Setting::Along, Setting::Steps, Setting::Glide]);
    } else {
        all.extend([Setting::Attack, Setting::Release]);
    }
    if matches!(kind, ControlKind::Xy(_)) {
        all.push(Setting::Direction);
    }
    all.push(Setting::Amount);
    all
}

/// How many cells to a line `count` of them make in `width`: as many as fit,
/// one fewer where that would leave the last alone.
fn to_a_line(count: usize, width: f32) -> usize {
    let fit = ((width + SPACE_XS) / (CELL + SPACE_XS)).floor().max(1.0) as usize;
    let fit = fit.min(count.max(1));
    if fit > 2 && count % fit == 1 {
        fit - 1
    } else {
        fit
    }
}

/// Draws `items` in equal cells, as many to a line as fit; a short last line
/// is filled.
fn cells<T>(ui: &mut Ui, items: &[T], mut draw: impl FnMut(&mut Ui, &T)) {
    let width = ui.available_width();
    for line in items.chunks(to_a_line(items.len(), width)) {
        let gaps = SPACE_XS * (line.len() as f32 - 1.0);
        let cell = ((width - gaps) / line.len() as f32).floor();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_XS;
            for item in line {
                ui.allocate_ui_with_layout(
                    egui::vec2(cell, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(cell);
                        draw(ui, item);
                    },
                );
            }
        });
    }
}

/// The movement as a line, and a dot where it is now. A level has no place
/// in a turn, so its dot is where the line is as high. Each hit has no line:
/// only the name of its response curve, to click on (D1359).
///
/// A click on it offers the shapes of an LFO or of stepping along, and the
/// response curves where they change something ([`bends`], D1371). An event's
/// press of a button has neither, and nothing is shown for it.
fn drawing(
    ui: &mut Ui,
    theme: &Palette,
    reaction: &mut Reaction,
    (kind, now, whole): (ControlKind, Now, f32),
    size: egui::Vec2,
) {
    if falls_back(reaction) {
        if bends(kind, reaction) {
            curve_button(ui, theme, reaction, size);
        }
        return;
    }
    let offered = shapes(reaction);
    let bends = bends(kind, reaction);
    let opens = bends || !offered.is_empty();
    let (sense, role) = if opens {
        (egui::Sense::click(), egui::Role::Button)
    } else {
        (egui::Sense::hover(), egui::Role::Image)
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if bends {
        curve_menu(&response, reaction);
    } else if opens {
        shape_menu(&response, reaction, offered, whole);
    }
    // One kept from another source is not drawn where it does nothing.
    let curve = if bends { reaction.curve } else { Curve::Linear };
    widgets::accessible(
        ui,
        &response,
        role,
        "Shape of the movement",
        None,
        egui::CornerRadius::same(theme::radius()),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        egui::CornerRadius::same(theme::radius()),
        theme::rgb(theme.app),
    );
    let inside = rect.shrink2(egui::vec2(SPACE_SM, SPACE_SM));
    let at = |x: f32, y: f32| {
        egui::pos2(
            inside.left() + inside.width() * x.clamp(0.0, 1.0),
            inside.bottom() - inside.height() * y.clamp(0.0, 1.0),
        )
    };
    let quiet = egui::Stroke::new(1.5, theme::rgb(theme.text_muted));
    let turn = match reaction.source {
        Source::Lfo { shape, both, .. } => Some((shape, both)),
        Source::Band { .. } | Source::Event { .. } => reaction.step.map(|step| (step.shape, false)),
    };
    let dot = if let Some((shape, both)) = turn {
        // A random shape is another line each turn; only its dot is true.
        if !matches!(shape, Shape::Steps | Shape::Drift) {
            let line = (0..=32_u8)
                .map(|i| {
                    // Just short of the end, where a ramp is at its top.
                    let x = f32::from(i) / 32.0;
                    at(x, shape.at(f64::from(x * 0.999), 0))
                })
                .collect();
            painter.add(egui::Shape::line(line, quiet));
        }
        let height = if both {
            f32::midpoint(now.value, 1.0)
        } else {
            now.value
        };
        at(now.place, height)
    } else {
        // Response curve: horizontal is the smoothed input, vertical its output.
        let line = (0..=32_u8)
            .map(|i| {
                let x = f32::from(i) / 32.0;
                at(x, curve.at(x))
            })
            .collect();
        painter.add(egui::Shape::line(line, quiet));
        // The runtime reports the shaped value; invert only for the dot.
        at(curve.input(now.value), now.value)
    };
    painter.circle_filled(dot, 3.5, theme::rgb(theme.accent));
    if response.has_focus() {
        // Again, over the drawing's own ground.
        widgets::focus_ring(ui, &response, egui::CornerRadius::same(theme::radius()));
    }
    if opens {
        // Hung on the drawing for its tooltip; the menu above is the answer.
        let _ = response.on_hover_text("Click to choose the shape");
    }
}

/// Whether the response curve of `reaction` changes what it does to a control
/// of `kind`. An event presses a button outright: it has no strength to bend.
fn bends(kind: ControlKind, reaction: &Reaction) -> bool {
    let button = matches!(kind, ControlKind::Bang(_));
    reaction.step.is_none()
        && match reaction.source {
            Source::Band { .. } => true,
            Source::Event { .. } => !button,
            Source::Lfo { .. } => false,
        }
}

/// Whether `reaction` moves the control and lets it go again (*Each hit*).
fn falls_back(reaction: &Reaction) -> bool {
    reaction.step.is_none()
        && match reaction.source {
            Source::Band { follow, .. } => follow == Follow::Hits,
            Source::Event { .. } => true,
            Source::Lfo { .. } => false,
        }
}

/// The response curves, and what each is called.
const CURVES: [(Curve, &str); 3] = [
    (Curve::Linear, "Linear"),
    (Curve::Exponential, "Exponential"),
    (Curve::Logarithmic, "Logarithmic"),
];

/// The name of the response curve, in the drawing's place. A click on it
/// offers the others.
fn curve_button(ui: &mut Ui, theme: &Palette, reaction: &mut Reaction, size: egui::Vec2) {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let radius = egui::CornerRadius::same(theme::radius());
    curve_menu(&response, reaction);
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        radius,
        theme::rgb(theme.app),
        egui::Stroke::new(1.0, theme::rgb(theme.border_strong)),
        egui::StrokeKind::Inside,
    );
    let name = CURVES
        .iter()
        .find(|(curve, _)| *curve == reaction.curve)
        .map_or("", |(_, name)| *name);
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        name,
        egui::TextStyle::Small.resolve(ui.style()),
        theme::rgb(theme.text),
    );
    widgets::accessible(
        ui,
        &response,
        egui::Role::Button,
        "Response curve",
        None,
        radius,
    );
    // Hung on the button for its tooltip; the menu above is the answer.
    let _ = response.on_hover_text("Click to choose the response curve");
}

/// The drawing's menu, on a click, Enter or a right click.
fn drawing_menu(response: &egui::Response, add: impl FnOnce(&mut Ui)) {
    if response.secondary_clicked() {
        // As on everything else that has a menu.
        egui::Popup::open_id(&response.ctx, egui::Popup::default_response_id(response));
    }
    widgets::button_menu(response, add);
}

/// The drawing's menu where nothing is moved along: how the reaction answers.
fn curve_menu(response: &egui::Response, reaction: &mut Reaction) {
    drawing_menu(response, |ui| {
        for (curve, name) in CURVES {
            let mark = (reaction.curve == curve).then_some(Icon::Check);
            if widgets::menu_item(ui, mark, name, true).clicked() {
                reaction.curve = curve;
                ui.close();
            }
        }
    });
}

/// The shapes `reaction` can move along: every LFO's for an LFO, those that
/// can be stepped along for one that steps, and none for the rest.
fn shapes(reaction: &Reaction) -> &'static [Shape] {
    if matches!(reaction.source, Source::Lfo { .. }) {
        &Shape::ALL
    } else if reaction.step.is_some() {
        &STEPPED
    } else {
        &[]
    }
}

/// The drawing's menu: a line for each of `offered`, the present one marked.
fn shape_menu(response: &egui::Response, reaction: &mut Reaction, offered: &[Shape], whole: f32) {
    let steps = reaction.step.is_some();
    let now = match reaction.source {
        Source::Lfo { shape, .. } => Some(shape),
        Source::Band { .. } | Source::Event { .. } => reaction.step.map(|step| step.shape),
    };
    let mut chosen = None;
    drawing_menu(response, |ui| {
        for shape in offered {
            let name = if steps {
                step_name(*shape)
            } else {
                shape_name(*shape)
            };
            let mark = (now == Some(*shape)).then_some(Icon::Check);
            if widgets::menu_item(ui, mark, name, true).clicked() {
                chosen = Some(*shape);
                ui.close();
            }
        }
    });
    if let Some(shape) = chosen {
        set_shape(reaction, shape, whole);
    }
}

/// Moves `reaction` along `shape` from now on. One that begins to go on from
/// the other end starts with the amount that brings it round, `whole`.
fn set_shape(reaction: &mut Reaction, shape: Shape, whole: f32) {
    if let Source::Lfo { shape: old, .. } = &mut reaction.source {
        *old = shape;
    }
    if let Some(steps) = &mut reaction.step {
        let wrapped = steps.wraps();
        steps.shape = shape;
        if steps.wraps() && !wrapped {
            reaction.amount = whole.copysign(reaction.amount);
        }
    }
}

fn pick(
    ui: &mut Ui,
    theme: &Palette,
    words: (&str, &str),
    labels: &[&str],
    selected: Option<usize>,
    scale: Scale,
) -> Option<usize> {
    controls::choice_row(ui, theme, words, labels, selected, scale)
}

/// Changes what is reacted to, with the attack and release that suit it.
/// The amount is the operator's and stays, and so does stepping along with
/// the time a step takes, whatever sets it off.
fn become_source(reaction: &mut Reaction, source: Source) {
    if reaction.step.is_some() && source.can_step() {
        reaction.source = source;
        return;
    }
    reaction.step = None;
    let (attack, release) = source.times();
    reaction.source = source;
    reaction.attack = attack;
    reaction.release = release;
}

/// What a reaction steps along, by the names it is offered under.
const STEPPED: [Shape; 5] = [
    Shape::RampUp,
    Shape::Exponential,
    Shape::Logarithmic,
    Shape::Triangle,
    Shape::Sine,
];

/// The most steps to a turn the card offers.
const MOST_STEPS: f32 = 64.0;

/// Seconds a step takes until the operator says otherwise: seen to move, and
/// there well before the next beat.
const STEP_TIME: f32 = 0.15;

const fn step_name(shape: Shape) -> &'static str {
    match shape {
        Shape::RampUp => "Ramp",
        Shape::Sine
        | Shape::Triangle
        | Shape::Exponential
        | Shape::Logarithmic
        | Shape::RampDown
        | Shape::Square
        | Shape::Steps
        | Shape::Drift => shape_name(shape),
    }
}

/// Whether stepping along is offered for a kind of control. A button has no
/// place to be, and a speed control already adds up.
fn can_step(kind: ControlKind) -> bool {
    match kind {
        ControlKind::Slider(mode) | ControlKind::Knob(mode) | ControlKind::Xy(mode) => {
            matches!(
                mode,
                strobe_scene::control::Mode::Plain | strobe_scene::control::Mode::Smooth
            )
        }
        ControlKind::Dropdown { .. } | ControlKind::Color { .. } => true,
        ControlKind::Toggle { .. } | ControlKind::Bang(_) => false,
    }
}

/// Whether a control called `name` looks the same at both ends of its range,
/// as a hue does (D1372). A scene does not say, so its name has to; one that
/// says how far or how fast a hue goes is not a hue.
fn wraps(name: &str) -> bool {
    const AMOUNTS: [&str; 6] = ["spread", "drift", "depth", "speed", "range", "amount"];
    let name = name.to_ascii_lowercase();
    name.contains("hue") && !AMOUNTS.iter().any(|word| name.contains(word))
}

/// The amount a ramp starts with: the whole range, or as much of it as
/// brings the control back to where it looks the same. The output's own hue
/// goes round the colours twice in its range (R21).
fn whole_turn(bank: &ControlBank, name: &str) -> f32 {
    if wraps(name) && strobe_scene::meta::is_output(bank) {
        0.5
    } else {
        1.0
    }
}

/// Draws one setting and writes what was chosen.
fn setting_cell(
    ui: &mut Ui,
    theme: &Palette,
    reaction: &mut Reaction,
    setting: Setting,
    (usual, whole): (f32, f32),
    scale: Scale,
) {
    let (attack, release) = reaction.source.times();
    match setting {
        Setting::Along => along_cell(ui, theme, reaction, whole, scale),
        Setting::Steps => {
            if let Some(steps) = &mut reaction.step {
                let before = f32::from(steps.count);
                let mut count = before;
                number(
                    ui,
                    theme,
                    ("Steps a turn", "", 0),
                    (1.0, MOST_STEPS.max(before), 16.0),
                    true,
                    &mut count,
                    scale,
                );
                steps.count = count.round() as u16;
            }
        }
        Setting::Glide => number(
            ui,
            theme,
            ("Glide", " s", 2),
            (0.0, MAX_ATTACK, STEP_TIME),
            true,
            &mut reaction.attack,
            scale,
        ),
        Setting::Shape | Setting::Turn | Setting::Speed => {
            lfo_cell(ui, theme, reaction, setting, scale);
        }
        Setting::Attack => number(
            ui,
            theme,
            ("Attack", " s", 2),
            (0.0, MAX_ATTACK, attack),
            true,
            &mut reaction.attack,
            scale,
        ),
        Setting::Release => number(
            ui,
            theme,
            ("Release", " s", 2),
            (0.0, MAX_RELEASE, release),
            true,
            &mut reaction.release,
            scale,
        ),
        Setting::Direction => axes_cell(ui, theme, reaction, scale),
        Setting::Amount => {
            let mut percent = reaction.amount * 100.0;
            number(
                ui,
                theme,
                ("Amount", "%", 0),
                (-100.0, 100.0, usual * 100.0),
                false,
                &mut percent,
                scale,
            );
            reaction.amount = percent / 100.0;
        }
        Setting::Sensitivity => {
            let mut percent = reaction.amount.abs() * 100.0;
            number(
                ui,
                theme,
                ("Sensitivity", "%", 0),
                (0.0, 100.0, 50.0),
                false,
                &mut percent,
                scale,
            );
            reaction.amount = percent / 100.0;
        }
    }
}

fn along_cell(ui: &mut Ui, theme: &Palette, reaction: &mut Reaction, whole: f32, scale: Scale) {
    let Some(steps) = reaction.step else {
        return;
    };
    if let Some(at) = pick(
        ui,
        theme,
        (
            "Along",
            "A ramp goes on from the other end, for a hue or an angle. An exponential one takes \
             small steps first and large ones last, a logarithmic one the other way round. \
             Triangle and Sine turn round and come back",
        ),
        &STEPPED.map(step_name),
        STEPPED.iter().position(|s| *s == steps.shape),
        scale,
    ) && let Some(shape) = STEPPED.get(at)
    {
        set_shape(reaction, *shape, whole);
    }
}

fn lfo_cell(ui: &mut Ui, theme: &Palette, reaction: &mut Reaction, setting: Setting, scale: Scale) {
    let Source::Lfo { shape, rate, .. } = &mut reaction.source else {
        return;
    };
    if setting == Setting::Shape {
        if let Some(at) = pick(
            ui,
            theme,
            ("Shape", "How it moves through one turn"),
            &Shape::ALL.map(shape_name),
            Shape::ALL.iter().position(|s| s == shape),
            scale,
        ) && let Some(chosen) = Shape::ALL.get(at)
        {
            *shape = *chosen;
        }
        return;
    }
    if setting == Setting::Speed {
        if let Rate::Hz(hz) = rate {
            number(
                ui,
                theme,
                ("Speed", " a second", 2),
                (SLOWEST, FASTEST, 0.5),
                true,
                hz,
                scale,
            );
        }
        return;
    }
    let mut names = [FREE; BEATS.len() + 1];
    for (name, (_, words)) in names.iter_mut().zip(BEATS) {
        *name = words;
    }
    let at = match rate {
        Rate::Beats(beats) => BEATS
            .iter()
            .position(|(b, _)| (b - *beats).abs() < f32::EPSILON),
        Rate::Hz(_) => Some(BEATS.len()),
    };
    if let Some(at) = pick(
        ui,
        theme,
        (
            "One turn",
            "In time with the music, or Free to set how many a second. At most three turns a \
             second, so it cannot strobe",
        ),
        &names,
        at,
        scale,
    ) {
        *rate = match BEATS.get(at) {
            Some((beats, _)) => Rate::Beats(*beats),
            None => Rate::Hz(0.5),
        };
    }
}

fn axes_cell(ui: &mut Ui, theme: &Palette, reaction: &mut Reaction, scale: Scale) {
    let all = [Axes::Both, Axes::X, Axes::Y];
    if let Some(at) = pick(
        ui,
        theme,
        ("Direction", "Which way the pad's point is moved"),
        &["Both", "Left-right", "Up-down"],
        all.iter().position(|a| *a == reaction.axes),
        scale,
    ) && let Some(axes) = all.get(at)
    {
        reaction.axes = *axes;
    }
}

/// One number, as the controls' own value bar.
fn number(
    ui: &mut Ui,
    theme: &Palette,
    (label, unit, places): (&str, &'static str, usize),
    (min, max, default): (f32, f32, f32),
    square: bool,
    value: &mut f32,
    scale: Scale,
) {
    let spec = Bar {
        label,
        min,
        max,
        default,
        output: None,
        live: None,
        unit,
        tag: None,
        mark: None,
        height: scale.bar_height(theme::density()),
        places: Some(places),
        bare: false,
        square,
    };
    let (response, _) = controls::bar(ui, theme, ("reaction", label), &spec, value);
    let tip = match label {
        "Attack" => "How long it takes to rise",
        "Release" => "How long it takes to fall back",
        "Glide" => "How long it takes to reach the next step; 0 jumps there",
        "Amount" => {
            "How far it goes from your value, of the control's whole range; below zero it goes down"
        }
        "Steps a turn" => "How many steps until it is back at the start",
        "Sensitivity" => "How small a hit is enough to press it",
        _ => "How many turns a second",
    };
    // Hung on the bar for its tooltip; `value` already holds the change.
    let _ = response.on_hover_text(tip);
}

/// What needs saying about a kind of control that does not simply move.
fn note(kind: ControlKind, reaction: &Reaction) -> Option<&'static str> {
    match kind {
        ControlKind::Toggle { smooth: false } => {
            Some("Flips past half way, at most three times a second.")
        }
        ControlKind::Dropdown { .. } => {
            Some("Steps through the list from your option, at most three times a second.")
        }
        ControlKind::Bang(_) => Some(match reaction.source {
            Source::Band { .. } => "Pressed by each hit, at most three times a second.",
            Source::Event { .. } => "Pressed each time it happens.",
            Source::Lfo { .. } => "Pressed once a turn.",
        }),
        ControlKind::Color { .. } => Some("Above zero goes lighter, below zero darker."),
        ControlKind::Slider(mode) | ControlKind::Knob(mode) | ControlKind::Xy(mode) => match mode {
            strobe_scene::control::Mode::Speed | strobe_scene::control::Mode::Traveler => {
                Some("Changes how fast it runs; it never jumps.")
            }
            strobe_scene::control::Mode::Plain | strobe_scene::control::Mode::Smooth => None,
        },
        ControlKind::Toggle { smooth: true } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_fill_a_line_and_none_is_left_alone() {
        assert_eq!(to_a_line(4, 1000.0), 4, "all on one line");
        assert_eq!(to_a_line(4, 720.0), 2, "three would leave one alone");
        assert_eq!(to_a_line(3, 720.0), 3);
        assert_eq!(to_a_line(5, 720.0), 3);
        assert_eq!(to_a_line(4, 100.0), 1, "a narrow column has one");
    }

    #[test]
    fn stepping_is_said_as_a_sentence() {
        for (shape, words) in [
            (Shape::RampUp, "Steps along a ramp"),
            (Shape::Exponential, "Steps along an exponential"),
            (Shape::Sine, "Steps along a sine"),
        ] {
            let reaction = Reaction {
                source: Source::Event { event: Event::Beat },
                attack: STEP_TIME,
                release: 0.0,
                amount: 1.0,
                axes: Axes::Both,
                curve: Curve::Linear,
                step: Some(Steps { shape, count: 16 }),
            };
            assert_eq!(
                sentence(&reaction),
                format!("{words} on every beat, 16 to a turn, +100%"),
                "{shape:?}"
            );
        }
    }

    #[test]
    fn step_along_is_last_after_each_hit_and_loudness() {
        let mut reaction = Reaction {
            source: Source::Band {
                band: Band::Bass,
                follow: Follow::Hits,
            },
            attack: 0.0,
            release: 0.0,
            amount: 0.5,
            axes: Axes::Both,
            curve: Curve::Linear,
            step: None,
        };
        let kind = ControlKind::Slider(strobe_scene::control::Mode::Plain);
        let names = |reaction: &Reaction| -> Vec<&'static str> {
            Does::offered(reaction, kind, true)
                .into_iter()
                .map(Does::name)
                .collect()
        };
        assert_eq!(
            names(&reaction),
            ["Each hit", "Loudness", "Step along"],
            "Lawrence's words first, stepping along third"
        );
        reaction.source = Source::Band {
            band: Band::Bass,
            follow: Follow::Level,
        };
        assert_eq!(
            names(&reaction),
            ["Each hit", "Loudness", "Step along"],
            "the list keeps its order whatever it does now"
        );
    }

    #[test]
    fn only_a_control_that_wraps_is_offered_stepping_along() {
        for name in ["hue", "Hue", "hue_shift", "planet_hue"] {
            assert!(wraps(name), "{name} is the same at both ends");
        }
        for name in ["speed", "hue_spread", "hue_drift", "depth_hue"] {
            assert!(!wraps(name), "{name} is not");
        }
        let kind = ControlKind::Slider(strobe_scene::control::Mode::Plain);
        let mut reaction = Reaction {
            source: Source::Event { event: Event::Beat },
            attack: 0.0,
            release: 0.0,
            amount: 0.5,
            axes: Axes::Both,
            curve: Curve::Linear,
            step: None,
        };
        let offered = |reaction: &Reaction, wraps| {
            Does::offered(reaction, kind, wraps).contains(&Does::StepAlong)
        };
        assert!(offered(&reaction, true), "one that wraps");
        assert!(!offered(&reaction, false), "one that does not");
        reaction.step = Some(Steps {
            shape: Shape::Triangle,
            count: 16,
        });
        assert!(offered(&reaction, false), "one saved stepping keeps it");
    }

    #[test]
    fn the_lfo_is_last_in_the_list() {
        let all = When::all();
        assert_eq!(all.first(), Some(&When::Band(Band::All)), "bands first");
        assert_eq!(all.last(), Some(&When::Lfo), "where it was before");
        assert_eq!(all.len(), Band::ALL.len() + Event::ALL.len() + 1, "all");
    }

    #[test]
    fn a_band_is_said_in_the_number_it_has() {
        for (band, words) in [
            (Band::Bass, "Reacts to how loud the bass is, +50%"),
            (Band::High, "Reacts to how loud the highs are, +50%"),
        ] {
            let reaction = Reaction {
                source: Source::Band {
                    band,
                    follow: Follow::Level,
                },
                attack: 0.0,
                release: 0.0,
                amount: 0.5,
                axes: Axes::Both,
                curve: Default::default(),
                step: None,
            };
            assert_eq!(sentence(&reaction), words, "{band:?}");
        }
    }
}

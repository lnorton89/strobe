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
//! numbers are set, and can still be dragged. The editor is rows in the
//! controls' own grammar ([`super::controls`]): what to react to, that
//! source's one or two choices, then Attack, Release and Amount.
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
    Axes, Band, Event, FASTEST, Follow, MAX_ATTACK, MAX_RELEASE, Rate, SLOWEST, Shape, Source,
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
    format!("Reacts to {to}, {:+.0}%", reaction.amount * 100.0)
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
        .corner_radius(egui::CornerRadius::same(theme::RADIUS))
        .inner_margin(theme::margin_xy(SPACE_SM, SPACE_SM));
    let drawn = frame.show(ui, |ui| {
        ui.push_id(("reaction", index), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = SPACE_XS;
            source_rows(ui, theme, &mut reaction, by_key, scale);
            if matches!(def.kind, ControlKind::Xy(_)) {
                axes_row(ui, theme, &mut reaction, scale);
            }
            number_rows(ui, theme, bank, index, &mut reaction, scale);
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
                if matches!(reaction.source, Source::Event { .. })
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
        if std::mem::discriminant(&reaction.source) != std::mem::discriminant(&before.source)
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

/// The rows that say what is reacted to.
fn source_rows(ui: &mut Ui, theme: &Palette, reaction: &mut Reaction, by_key: bool, scale: Scale) {
    let kind = match reaction.source {
        Source::Band { .. } => 0,
        Source::Event { .. } => 1,
        Source::Lfo { .. } => 2,
    };
    if by_key {
        controls::focus_next_choice(ui);
    }
    let picked = controls::choice_row(
        ui,
        theme,
        (
            "React to",
            "A band of the sound, something that happens in the music, or a steady movement",
        ),
        &["Band", "Event", "LFO"],
        Some(kind),
        scale,
    );
    if let Some(picked) = picked {
        let source = match picked {
            0 => FIRST,
            1 => Source::Event { event: Event::Beat },
            _ => Source::Lfo {
                shape: Shape::Sine,
                rate: Rate::Beats(4.0),
                both: false,
            },
        };
        become_source(reaction, source);
    }
    match reaction.source {
        Source::Band { band, follow } => {
            if let Some(at) = pick(
                ui,
                theme,
                (
                    "Band",
                    "The same bands the scenes hear, after Reactivity and the audio delay. Window \
                     is your own, set in Settings, Audio",
                ),
                &Band::ALL.map(band_name),
                Band::ALL.iter().position(|b| *b == band),
                scale,
            ) && let Some(band) = Band::ALL.get(at)
            {
                reaction.source = Source::Band {
                    band: *band,
                    follow,
                };
            }
            let follows = [Follow::Hits, Follow::Level];
            if let Some(at) = pick(
                ui,
                theme,
                (
                    "Moves with",
                    "Each hit in the band, or how loud the band is",
                ),
                &["Each hit", "Loudness"],
                follows.iter().position(|f| *f == follow),
                scale,
            ) && let Some(follow) = follows.get(at)
            {
                become_source(
                    reaction,
                    Source::Band {
                        band,
                        follow: *follow,
                    },
                );
            }
        }
        Source::Event { event } => {
            if let Some(at) = pick(
                ui,
                theme,
                (
                    "Event",
                    "Bars start where the music's do once Strobe is sure of them, and on every \
                     fourth beat until then",
                ),
                &Event::ALL.map(event_name),
                Event::ALL.iter().position(|e| *e == event),
                scale,
            ) && let Some(event) = Event::ALL.get(at)
            {
                become_source(reaction, Source::Event { event: *event });
            }
        }
        Source::Lfo { shape, rate, both } => {
            lfo_rows(ui, theme, reaction, (shape, rate, both), scale);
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
/// The amount is the operator's and stays.
fn become_source(reaction: &mut Reaction, source: Source) {
    let (attack, release) = source.times();
    reaction.source = source;
    reaction.attack = attack;
    reaction.release = release;
}

fn lfo_rows(
    ui: &mut Ui,
    theme: &Palette,
    reaction: &mut Reaction,
    (shape, rate, both): (Shape, Rate, bool),
    scale: Scale,
) {
    let (mut shape, mut rate, mut both) = (shape, rate, both);
    if let Some(at) = pick(
        ui,
        theme,
        ("Shape", "How it moves through one turn"),
        &Shape::ALL.map(shape_name),
        Shape::ALL.iter().position(|s| *s == shape),
        scale,
    ) && let Some(chosen) = Shape::ALL.get(at)
    {
        shape = *chosen;
    }
    let mut names = [FREE; BEATS.len() + 1];
    for (name, (_, words)) in names.iter_mut().zip(BEATS) {
        *name = words;
    }
    let at = match rate {
        Rate::Beats(beats) => BEATS
            .iter()
            .position(|(b, _)| (b - beats).abs() < f32::EPSILON),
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
        rate = match BEATS.get(at) {
            Some((beats, _)) => Rate::Beats(*beats),
            None => Rate::Hz(0.5),
        };
    }
    if let Rate::Hz(hz) = &mut rate {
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
    if let Some(at) = pick(
        ui,
        theme,
        (
            "Swings",
            "Away from your value and back, or to both sides of it",
        ),
        &["One way", "Both ways"],
        Some(usize::from(both)),
        scale,
    ) {
        both = at == 1;
    }
    reaction.source = Source::Lfo { shape, rate, both };
}

fn axes_row(ui: &mut Ui, theme: &Palette, reaction: &mut Reaction, scale: Scale) {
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

/// Attack, Release and Amount, as far as the control has a use for them.
fn number_rows(
    ui: &mut Ui,
    theme: &Palette,
    bank: &ControlBank,
    index: usize,
    reaction: &mut Reaction,
    scale: Scale,
) {
    let defs = bank.shared_defs();
    let Some(def) = defs.get(index) else { return };
    if matches!(def.kind, ControlKind::Bang(_)) {
        if matches!(reaction.source, Source::Band { .. }) {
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
        return;
    }
    let (attack, release) = reaction.source.times();
    number(
        ui,
        theme,
        ("Attack", " s", 2),
        (0.0, MAX_ATTACK, attack),
        true,
        &mut reaction.attack,
        scale,
    );
    number(
        ui,
        theme,
        ("Release", " s", 2),
        (0.0, MAX_RELEASE, release),
        true,
        &mut reaction.release,
        scale,
    );
    let target = bank.target(index).copied().unwrap_or_default();
    let usual = Reaction::new(reaction.source, def, &target).amount;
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
        "Amount" => {
            "How far it goes from your value, of the control's whole range; below zero it goes down"
        }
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
            };
            assert_eq!(sentence(&reaction), words, "{band:?}");
        }
    }
}

// ============================================================================
// Module:       strobe_app::ui::macros
// Description:  The Performance Macros strip under the preview: the
//               operator's pinned macros, each a card that says what it acts
//               on, whether it can right now, and which MIDI or OSC source
//               drives it.
//
// Dependencies: egui; strobe-io (Macro, Target, State); strobe-scene
//               (ControlBank); super::{controls, map, model, theme, widgets},
//               crate::{remote, workspace}
// ============================================================================

//! Performance Macros, stage 2 (UI_DESIGN section 8, D175).
//!
//! A macro is a persistent, performance-facing binding: a name, a target
//! that is looked up in whatever scene is playing, a pin and a place in the
//! order. The strip draws the **pinned** macros in the operator's order.
//!
//! Each card shows:
//!
//! - a **source badge** for what it acts on (`SCENE`, `META`, `PLAYLIST`,
//!   `SYSTEM`) and its name;
//! - its **state** whenever it is not simply working: *unavailable in
//!   current scene* (muted, with the widget replaced by that sentence),
//!   *broken*, *disabled*, *learning*, *conflict*, each as a word and an
//!   icon;
//! - a **MIDI** or **OSC** tag with the controller that drives it, when one
//!   does;
//! - a widget fitted to the target: a value bar for a slider or knob (the
//!   Controls rows' own, with their gestures, D862), a switch,
//!   a trigger button, a dropdown, a colour swatch, or a button for a
//!   command, a cue, a fav slot or a preset.
//!
//! The widget writes the same [`ControlBank`] entry the inspector and a
//! fader do, so there is one control model. Right-click a card for Reset and
//! what its control reacts to (D1225), Learn, Unpin and the order. A scene change never deletes or reorders a macro;
//! one whose control the new scene lacks goes muted until a scene that has
//! it plays.
//!
//! **With no macros at all** the strip falls back to its stage 1 behaviour,
//! the playing scene's first controls marked `SCENE`, so a new install is
//! not an empty bar. The moment one macro exists, only macros are shown.

use super::controls;
use super::map;
use super::model::Action;
use super::reactions::Ask;
use super::state::UiState;
use super::theme::{self, SPACE_SM, SPACE_XS};
use super::widgets;
use crate::icon::Icon;
use crate::palette::Palette;
use crate::remote::{Evaluated, Remote};
use crate::workspace::Pane;
use egui::{CornerRadius, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2};
use std::rc::Rc;
use strobe_io::target::{BankId, Flat, State, flatten, locate_control};
use strobe_io::{Macro, Resolution, Target};
use strobe_scene::control::{ControlBank, ControlKind, Mode};

/// The most scene controls the stage 1 fallback shows.
pub const MAX_MACROS: usize = 6;

/// The narrowest a macro cell is, in points.
const CELL_WIDTH: f32 = 168.0;

/// The least a card's value bar is drawn, in points.
const BAR_LEAST: f32 = 16.0;

/// The height of the strip.
pub const STRIP_HEIGHT: f32 = 60.0;

/// How many cells fit in `width`, between 1 and [`MAX_MACROS`].
pub fn cells_that_fit(width: f32, gap: f32) -> usize {
    if !width.is_finite() || width <= 0.0 {
        return 1;
    }
    (((width + gap) / (CELL_WIDTH + gap)).floor() as usize).clamp(1, MAX_MACROS)
}

/// How wide each of `count` cells is in `width`: they share all of it, so
/// the strip spans the bar as the empty strip does (a capped cell left
/// 480 points dead before BLACKOUT at 1600 wide). More cells than fit keep
/// the narrowest width ([`CELL_WIDTH`]) and scroll.
pub fn cell_width(width: f32, gap: f32, count: usize) -> f32 {
    if !width.is_finite() || count == 0 {
        return CELL_WIDTH;
    }
    let count = count as f32;
    ((width - gap * (count - 1.0)) / count).max(CELL_WIDTH)
}

/// The first `count` controls of the bank, in declaration order.
pub fn pick(bank: &ControlBank, count: usize) -> Vec<usize> {
    (0..bank.defs().len()).take(count).collect()
}

/// What the strip needs, bundled so the call site stays readable.
pub struct Strip<'a> {
    /// The playing scene's controls.
    pub scene: Option<&'a mut ControlBank>,
    /// The meta controls.
    pub meta: Option<&'a mut ControlBank>,
    /// Show control: the macro set and the mappings.
    pub remote: &'a mut Remote,
    /// The playing scene's preset names.
    pub presets: &'a [String],
    /// The presentation state, for the XY button: it opens the controls.
    pub view: &'a mut UiState,
}

/// What one card is about to draw, gathered before anything is mutated.
struct Card {
    found: Macro,
    resolution: Resolution,
    /// `MIDI` or `OSC`, when a controller drives it.
    tag: Option<String>,
    /// The card's tooltip: which controllers drive it and the reach of a
    /// fader on it; `None` when there is neither.
    hover: Option<String>,
}

/// The cards drawn from one evaluation, with it.
type KeptCards = (Rc<Evaluated>, Rc<[Card]>);

thread_local! {
    /// The cards drawn from one [`Remote::evaluated`]: rebuilt only when
    /// that is (a new handle), so a frame with nothing changed copies no
    /// macro and formats no tooltip (D800).
    static CARDS: std::cell::RefCell<Option<KeptCards>> =
        const { std::cell::RefCell::new(None) };
}

/// The pinned macros' cards for `evaluated`, from the last frame's when it
/// is the same evaluation.
fn cards(remote: &Remote, evaluated: &Rc<Evaluated>) -> Rc<[Card]> {
    let kept = CARDS.with(|cards| {
        cards
            .borrow()
            .as_ref()
            .filter(|(from, _)| Rc::ptr_eq(from, evaluated))
            .map(|(_, cards)| Rc::clone(cards))
    });
    if let Some(cards) = kept {
        return cards;
    }
    let cards: Rc<[Card]> = remote
        .engine
        .macros
        .all()
        .iter()
        .zip(&evaluated.macros)
        .filter(|(found, _)| found.pinned)
        .map(|(found, resolution)| {
            let tip = remote
                .mappings_for_macro(found.id)
                .map(|m| m.source.label())
                .collect::<Vec<_>>()
                .join(", ");
            Card {
                tag: remote
                    .mappings_for_macro(found.id)
                    .next()
                    .map(|m| m.source.badge().to_string()),
                hover: hover_text(&tip, found.range),
                found: found.clone(),
                resolution: resolution.clone(),
            }
        })
        .collect();
    CARDS.with(|kept| {
        *kept.borrow_mut() = Some((Rc::clone(evaluated), Rc::clone(&cards)));
    });
    cards
}

/// A card's tooltip: the controllers that drive it (`tip`, joined) and a
/// fader's reach; `None` when there is neither.
fn hover_text(tip: &str, range: Option<[f32; 2]>) -> Option<String> {
    let reach = range.map(|[low, high]| {
        format!(
            "; a fader reaches {:.0}% to {:.0}% of the range",
            low * 100.0,
            high * 100.0
        )
    });
    if tip.is_empty() && reach.is_none() {
        return None;
    }
    let driven = if tip.is_empty() {
        "No source yet".to_owned()
    } else {
        format!("Driven by {tip}")
    };
    Some(format!("{driven}{}", reach.unwrap_or_default()))
}

/// Draws the strip. Returns what a card's menu asked of its control's
/// reaction, and which bank the control is in.
pub fn strip(
    ui: &mut Ui,
    theme: &Palette,
    strip: Strip<'_>,
    actions: &mut Vec<Action>,
) -> Option<(BankId, Ask)> {
    let Strip {
        mut scene,
        mut meta,
        remote,
        presets,
        view,
    } = strip;
    if remote.engine.macros.is_empty() {
        return legacy(ui, theme, scene, view).map(|ask| (BankId::Scene, ask));
    }
    let evaluated = remote.evaluated(scene.as_deref(), meta.as_deref(), presets);
    let cards = cards(remote, &evaluated);
    if cards.is_empty() {
        placeholder(
            ui,
            theme,
            "Every macro is unpinned. Pin one in Mappings to put it here.",
        );
        return None;
    }
    let mut intent: Option<(u32, Intent)> = None;
    let mut react = None;
    let width = cell_width(
        ui.available_width(),
        ui.spacing().item_spacing.x,
        cards.len(),
    );
    egui::ScrollArea::horizontal()
        .id_salt("macro-strip")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                for card in cards.iter() {
                    let reach = Reach {
                        scene: scene.as_deref_mut(),
                        meta: meta.as_deref_mut(),
                        width,
                        react: &mut react,
                    };
                    if let Some(chosen) = cell(ui, theme, card, reach, remote, view, actions) {
                        intent = Some((card.found.id, chosen));
                    }
                }
            });
        });
    if let Some((id, chosen)) = intent {
        match chosen {
            Intent::Learn => {
                let target = Target::Macro { id };
                if remote.engine.is_learning_target(&target) {
                    remote.engine.cancel_learn();
                } else {
                    remote.engine.arm_new(target);
                }
            }
            Intent::Unpin => remote.engine.macros.set_pinned(id, false),
            Intent::Earlier => {
                remote.engine.macros.move_among_pinned(id, true);
            }
            Intent::Later => {
                remote.engine.macros.move_among_pinned(id, false);
            }
        }
    }
    react
}

/// What a card's context menu asked for.
#[derive(Clone, Copy)]
enum Intent {
    Learn,
    Unpin,
    Earlier,
    Later,
}

/// The two banks, lent to one card at a time, the card's width, and where
/// what its menu asks of a reaction goes.
struct Reach<'a> {
    scene: Option<&'a mut ControlBank>,
    meta: Option<&'a mut ControlBank>,
    width: f32,
    react: &'a mut Option<(BankId, Ask)>,
}

/// The stage 1 strip: the playing scene's first controls. Returns what a
/// card's menu asked of its control's reaction.
fn legacy(
    ui: &mut Ui,
    theme: &Palette,
    bank: Option<&mut ControlBank>,
    view: &mut UiState,
) -> Option<Ask> {
    let gap = ui.spacing().item_spacing.x;
    let count = cells_that_fit(ui.available_width(), gap);
    let Some(bank) = bank else {
        placeholder(
            ui,
            theme,
            "The playing scene's controls appear here, or the ones you pin.",
        );
        return None;
    };
    let picked = pick(bank, count);
    if picked.is_empty() {
        placeholder(ui, theme, "This scene has no controls to pin.");
        return None;
    }
    let mut react = None;
    let width = cell_width(ui.available_width(), gap, picked.len());
    ui.horizontal(|ui| {
        for index in picked {
            let Some(name) = bank
                .defs()
                .get(index)
                .map(|d| super::cache::display_name(&d.name))
            else {
                continue;
            };
            let response = frame(
                ui,
                theme,
                None,
                width,
                ("macro-legacy", index),
                |ui, width| {
                    header(ui, theme, "SCENE", &name, None, width);
                    control_body(ui, theme, bank, (index, None), width, (&mut *view, None));
                },
            );
            widgets::context_menu_over(&response, response.rect, |ui| {
                control_items(ui, &response, bank, (index, None), &mut react);
            });
        }
    });
    react
}

/// The lines a card's menu has for the control it moves: Reset where it has
/// a bar, then what it reacts to, in the words of the control's own row
/// (D1225).
fn control_items(
    ui: &mut Ui,
    response: &egui::Response,
    bank: &mut ControlBank,
    (index, component): (usize, Option<usize>),
    react: &mut Option<Ask>,
) {
    let defs = bank.shared_defs();
    let Some(def) = defs.get(index) else {
        return;
    };
    let bar = match def.kind {
        ControlKind::Slider(_) | ControlKind::Knob(_) => true,
        ControlKind::Xy(_) | ControlKind::Color { .. } => component.is_some(),
        ControlKind::Toggle { .. } | ControlKind::Bang(_) | ControlKind::Dropdown { .. } => false,
    };
    if bar {
        let c = component.unwrap_or(0);
        let now = bank
            .target(index)
            .map_or(def.default[c], |target| target[c]);
        let modified = (now - def.default[c]).abs() > (def.max[c] - def.min[c]).abs() * 0.001;
        if widgets::menu_item(ui, Some(Icon::Reset), "Reset to the default", modified).clicked() {
            write_rail(bank, index, component, true, None);
            ui.close();
        }
    }
    controls::Reacts::of(bank, index).items(ui, response, react);
}

fn placeholder(ui: &mut Ui, theme: &Palette, text: &str) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), STRIP_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_stroke(
        rect.shrink(1.0),
        CornerRadius::same(theme::radius()),
        Stroke::new(1.0, theme::rgb(theme.border)),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::TextStyle::Small.resolve(ui.style()),
        theme::rgb(theme.text_faint),
    );
}

/// A macro's identity colour `index` (below `strobe_io::macros::COLOURS`),
/// from the theme's series ramp, so it follows the theme (D210).
pub fn macro_colour(theme: &Palette, index: u8) -> crate::color::Rgb {
    theme.series(usize::from(index), usize::from(strobe_io::macros::COLOURS))
}

/// A card's frame, `width` wide; `body` draws inside it with the inner
/// width. A macro with a colour gets a band of it along the top.
fn frame(
    ui: &mut Ui,
    theme: &Palette,
    colour: Option<crate::color::Rgb>,
    width: f32,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    body: impl FnOnce(&mut Ui, f32),
) -> egui::Response {
    // Clicked for its menu but not a Tab stop: the control inside is the
    // card's stop, and a stop on the frame would be one with nothing on
    // Enter (U-10).
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, STRIP_HEIGHT), Sense::CLICK);
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius::same(theme::radius()),
        theme::rgb(theme.raised),
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(theme::radius()),
        Stroke::new(1.0, theme::rgb(theme.border)),
        StrokeKind::Inside,
    );
    if let Some(colour) = colour {
        let band = Rect::from_min_size(rect.min, Vec2::new(rect.width(), 3.0));
        painter.rect_filled(
            band,
            CornerRadius {
                nw: theme::radius(),
                ne: theme::radius(),
                sw: 0,
                se: 0,
            },
            theme::rgb(colour),
        );
    }
    let inner = rect.shrink2(Vec2::new(SPACE_SM, SPACE_XS + 1.0));
    // A child that is *not* merged back into the row: a widget that is
    // wider than its cell must overflow into the clip, not push the next
    // cell along.
    let mut child = ui.new_child(
        UiBuilder::new()
            // Each card is its own id scope, so two cards on one control
            // (a Meta and a scene control at one index, or two ranges on
            // one control) do not share a rail or a dropdown id.
            .id_salt(id_salt)
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(inner.expand(1.0));
    // A row is as tall as its text here, not the window's interact height
    // (which density sets): the header, the value and the rail must fit
    // the card at every density, or the rail is clipped off its bottom.
    let interact = Vec2::new(child.spacing().interact_size.x, 14.0);
    super::cache::spacing(&mut child, Vec2::new(SPACE_XS, 2.0), Some(interact));
    body(&mut child, inner.width());
    response
}

/// The card's first line: a source badge, the name, and a tag on the right.
fn header(ui: &mut Ui, theme: &Palette, badge: &str, name: &str, tag: Option<&str>, width: f32) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(badge)
                .size(9.0)
                .strong()
                .color(theme::rgb(theme.accent)),
        );
        let room = width - 52.0 - tag.map_or(0.0, |t| t.len() as f32 * 6.0);
        let galley = widgets::truncated(
            ui,
            name,
            egui::TextStyle::Small.resolve(ui.style()),
            theme.text,
            room,
        );
        let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
        ui.painter()
            .galley(rect.min, galley, theme::rgb(theme.text));
        if let Some(tag) = tag {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(tag)
                        .size(9.0)
                        .color(theme::rgb(theme.text_muted)),
                );
            });
        }
    });
}

/// A small line of `text` cut to one line of `width` with an ellipsis, the
/// whole of it in the tooltip.
fn one_line(ui: &mut Ui, text: &str, colour: crate::color::Rgb, width: f32) {
    let galley = widgets::truncated(
        ui,
        text,
        egui::TextStyle::Small.resolve(ui.style()),
        colour,
        width,
    );
    let elided = galley.elided;
    let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, theme::rgb(colour));
    if elided {
        response.on_hover_text(text);
    }
}

/// One macro card. Returns what its context menu asked for.
fn cell(
    ui: &mut Ui,
    theme: &Palette,
    card: &Card,
    mut reach: Reach<'_>,
    remote: &Remote,
    view: &mut UiState,
    actions: &mut Vec<Action>,
) -> Option<Intent> {
    let found = &card.found;
    let state = card.resolution.state;
    let usable = matches!(state, State::Resolved | State::Learning | State::Conflict);
    let flat = flatten(&found.target, &remote.engine.macros);
    let learning = remote
        .engine
        .is_learning_target(&Target::Macro { id: found.id });
    let colour = found.color.map(|index| macro_colour(theme, index));
    let response = frame(
        ui,
        theme,
        colour,
        reach.width,
        ("macro-card", found.id),
        |ui, width| {
            let badge = match &flat {
                Ok(flat) => flat.target.badge(),
                Err(_) => found.target.badge(),
            };
            header(ui, theme, badge, &found.name, card.tag.as_deref(), width);
            if !usable {
                let (icon, colour) = map::state_look(theme, state);
                ui.horizontal(|ui| {
                    crate::ui::icon::show(
                        ui,
                        icon,
                        crate::ui::icon::DISCLOSURE,
                        theme::rgb(colour),
                    );
                    let sentence = match state {
                        State::Unavailable => "unavailable in current scene",
                        State::Disabled => "disabled",
                        State::Broken => "broken",
                        State::Resolved | State::Learning | State::Conflict => "",
                    };
                    // Beside the icon, in what is left of the card.
                    let room = ui.available_width();
                    one_line(ui, sentence, theme.text_muted, room);
                });
                return;
            }
            if state == State::Learning || learning {
                ui.label(
                    egui::RichText::new("move a control to bind it")
                        .small()
                        .color(theme::rgb(theme.accent)),
                );
                return;
            }
            // A conflict is said, with its own cause, and the card stays
            // playable: nothing is blocked (D713, D751).
            if state == State::Conflict {
                // One line, whole in the tooltip: a second line would push
                // the value bar and its readout past the card's bottom.
                one_line(ui, &card.resolution.reason, theme.warning, width);
            }
            let Ok(flat) = flat else { return };
            let hover = card.hover.as_deref();
            body(ui, theme, &flat, &mut reach, (view, hover), width, actions);
        },
    );
    let mut chosen = None;
    // Over the whole card: a right click on the bar or the switch, which
    // cover most of it, is one on the card (D862, D1225).
    widgets::context_menu_over(&response, response.rect, |ui| {
        if usable
            && let Ok(flat) = flatten(&found.target, &remote.engine.macros)
            && matches!(flat.target, Target::Control { .. } | Target::Meta { .. })
            && let Ok(at) = locate_control(&flat, reach.scene.as_deref(), reach.meta.as_deref())
            && let Some(bank) = match at.bank {
                BankId::Scene => reach.scene.as_deref_mut(),
                BankId::Meta => reach.meta.as_deref_mut(),
            }
        {
            let mut ask = None;
            control_items(ui, &response, bank, (at.index, at.component), &mut ask);
            if let Some(ask) = ask {
                *reach.react = Some((at.bank, ask));
            }
        }
        card_items(ui, &mut chosen);
    });
    if let Some(text) = &card.hover {
        super::help::tooltip(response, text);
    }
    chosen
}

/// The entries every card's menu has: what to do with the macro.
fn card_items(ui: &mut Ui, chosen: &mut Option<Intent>) {
    let items = [
        ("Learn what moves it", Intent::Learn),
        ("Move earlier", Intent::Earlier),
        ("Move later", Intent::Later),
        ("Unpin", Intent::Unpin),
    ];
    for (label, intent) in items {
        if widgets::menu_item(ui, None, label, true).clicked() {
            *chosen = Some(intent);
            ui.close();
        }
    }
}

/// The widget for a macro whose target is found.
fn body(
    ui: &mut Ui,
    theme: &Palette,
    flat: &Flat<'_>,
    reach: &mut Reach<'_>,
    (view, hover): (&mut UiState, Option<&str>),
    width: f32,
    actions: &mut Vec<Action>,
) {
    match flat.target {
        Target::Control { .. } | Target::Meta { .. } => {
            let Ok(found) = locate_control(flat, reach.scene.as_deref(), reach.meta.as_deref())
            else {
                return;
            };
            let bank = match found.bank {
                BankId::Scene => reach.scene.as_deref_mut(),
                BankId::Meta => reach.meta.as_deref_mut(),
            };
            if let Some(bank) = bank {
                control_body(
                    ui,
                    theme,
                    bank,
                    (found.index, found.component),
                    width,
                    (&mut *view, hover),
                );
            }
        }
        Target::Command { id } => {
            let label = crate::commands::CommandId::from_id(id)
                .map_or_else(|| id.clone(), |command| command.name().to_string());
            if controls::bang_button(ui, theme, &label).clicked() {
                actions.push(Action::RunCommand(id.clone()));
            }
        }
        Target::Cue { number } => {
            if controls::bang_button(ui, theme, &format!("Jump to cue {number}")).clicked() {
                actions.push(Action::JumpToCue(number.saturating_sub(1) as usize));
            }
        }
        Target::FavSlot { slot } => {
            if controls::bang_button(ui, theme, &format!("Recall fav {slot}")).clicked() {
                actions.push(Action::RecallFav(usize::from(*slot).saturating_sub(1)));
            }
        }
        Target::Preset { name } => {
            if controls::bang_button(ui, theme, &format!("Recall {name}")).clicked() {
                actions.push(Action::RecallPreset(name.clone()));
            }
        }
        Target::Macro { .. } | Target::Deck | Target::DeckMode | Target::Window { .. } => {}
        Target::Action(action) => {
            let label = target_label_capitalised(&Target::Action(action.clone()));
            if controls::bang_button(ui, theme, &label).clicked() {
                actions.push(Action::ControlAction(action.clone()));
            }
        }
    }
}

/// The widget for one control, sized for a card. `at` is the control's
/// index and the channel of a pad or colour it drives; `with` is the view,
/// and the card's tooltip, which the bar covers and must carry.
fn control_body(
    ui: &mut Ui,
    theme: &Palette,
    bank: &mut ControlBank,
    at: (usize, Option<usize>),
    width: f32,
    with: (&mut UiState, Option<&str>),
) {
    let (index, component) = at;
    let (view, hover) = with;
    let defs = bank.shared_defs();
    let Some(def) = defs.get(index) else {
        return;
    };
    let target = bank.target(index).copied().unwrap_or_default();
    match (def.kind, component) {
        (ControlKind::Slider(_) | ControlKind::Knob(_), _)
        | (ControlKind::Xy(_) | ControlKind::Color { .. }, Some(_)) => {
            let c = component.unwrap_or(0);
            let (min, max, default) = (def.min[c], def.max[c], def.default[c]);
            let mut value = if target[c].is_finite() {
                target[c]
            } else {
                default
            };
            let eased = bank
                .output(index)
                .and_then(|output| output.get(c))
                .copied()
                .unwrap_or(value);
            let (output, unit) = bar_output(def.kind, eased);
            let live = bank.live(index).and_then(|live| live.get(c)).copied();
            let mark = controls::Reacts::of(bank, index).mark(&[]);
            let name = super::cache::display_name(&def.name);
            // The card's header says what the macro is; the bar is the value
            // and its gestures, as a row's (D862).
            let spec = controls::Bar {
                label: "",
                min,
                max,
                default,
                output: output.filter(|_| live.is_none()),
                live,
                unit,
                tag: None,
                mark: mark.as_deref(),
                // The finger-sized bar, or what is left under the header and a
                // conflict's sentence: the bar is never cut off by its card.
                height: controls::Scale::Touch
                    .bar_height(theme::density())
                    .min(ui.available_height())
                    .max(BAR_LEAST),
                places: None,
                bare: false,
                square: false,
            };
            // As a row's: the bank's definitions are in the identity, so a
            // number being typed does not outlive a scene change (D858).
            let identity = (index, c, &def.name, defs.as_ptr() as usize);
            let (response, out) = controls::bar(ui, theme, identity, &spec, &mut value);
            super::widgets::describe_slider(&response, ui.is_enabled(), &name, f64::from(value));
            bar_tip(&response, def, &spec, hover);
            write_rail(
                bank,
                index,
                component,
                out.reset,
                out.changed.then_some(value),
            );
        }
        (ControlKind::Toggle { .. }, _) => {
            let on = def.normalize(0, target[0]) >= 0.5;
            let label = if on { "ON" } else { "OFF" };
            if widgets::tool_button(ui, theme, Icon::Check, label, on, "Toggle").clicked() {
                let next = if on { def.min[0] } else { def.max[0] };
                bank.set(index, Some(0), &[next]);
            }
        }
        (ControlKind::Bang(_), _) => {
            if controls::bang_button(ui, theme, "Trigger").clicked() {
                bank.press(index);
            }
        }
        (ControlKind::Dropdown { .. }, _) => {
            let selected =
                (target[0].round().max(0.0) as usize).min(def.labels.len().saturating_sub(1));
            let options: Vec<(usize, &str)> = def
                .labels
                .iter()
                .enumerate()
                .map(|(option, label)| (option, label.as_str()))
                .collect();
            let mut chosen = selected;
            if widgets::select(
                ui,
                ("macro-dropdown", index),
                &super::cache::display_name(&def.name),
                &mut chosen,
                &options,
                width - 4.0,
            )
            .changed()
            {
                bank.set(index, Some(0), &[chosen as f32]);
            }
        }
        (ControlKind::Color { .. }, None) => {
            let mut rgb = target;
            if controls::swatch(ui, theme, &mut rgb, Vec2::new(44.0, 16.0)).changed() {
                bank.set(index, None, &rgb);
            }
        }
        (ControlKind::Xy(_), None) => {
            if widgets::tool_button(
                ui,
                theme,
                Icon::Controls,
                "XY pad",
                false,
                "Show the scene's controls, where the XY pad has room: a macro cell is too small \
                 for one",
            )
            .clicked()
            {
                // The Controls page, where the pad is large (D291). Opening
                // the side panel alone showed it only if its Controls tab
                // happened to be the chosen one.
                view.panes.open(Pane::Controls);
            }
        }
    }
}

/// What a card's bar draws as its smoothed output, and said after its
/// number: a speed control's output is a running phase, not a value on its
/// range, so it gets no line and a rate's unit (as a row's, D510).
fn bar_output(kind: ControlKind, eased: f32) -> (Option<f32>, &'static str) {
    match kind {
        ControlKind::Slider(mode) | ControlKind::Knob(mode) => match mode {
            Mode::Plain | Mode::Smooth => (Some(eased), ""),
            Mode::Speed | Mode::Traveler => (None, " /s"),
        },
        ControlKind::Xy(_) | ControlKind::Color { .. } => (Some(eased), ""),
        ControlKind::Toggle { .. } | ControlKind::Bang(_) | ControlKind::Dropdown { .. } => {
            (None, "")
        }
    }
}

/// A card's bar tooltip: the control's description, its range and default,
/// and what drives the macro (the card's own tooltip, which the bar covers).
fn bar_tip(
    response: &egui::Response,
    def: &strobe_scene::control::ControlDef,
    spec: &controls::Bar<'_>,
    driven: Option<&str>,
) {
    let places = controls::decimals(spec.min, spec.max);
    response.clone().on_hover_ui(|ui| {
        if let Some(text) = &def.description {
            ui.label(text);
        }
        ui.label(format!(
            "{:.places$} to {:.places$}{}, default {:.places$}",
            spec.min, spec.max, spec.unit, spec.default
        ));
        if let Some(text) = driven {
            ui.label(text);
        }
    });
}

/// A target's label with its first letter upper-cased, for a button.
fn target_label_capitalised(target: &Target) -> String {
    let label = target.label();
    let mut chars = label.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// What a card's rail did, written to the bank: a reset puts back the
/// default of the component the macro drives (all of a slider), a drag sets
/// that component.
fn write_rail(
    bank: &mut ControlBank,
    index: usize,
    component: Option<usize>,
    reset: bool,
    value: Option<f32>,
) {
    let c = component.unwrap_or(0);
    if reset {
        // `set_default` writes every component: an xy or colour card that
        // drives one would snap the others back too.
        match (
            component,
            bank.defs().get(index).and_then(|def| def.default.get(c)),
        ) {
            (Some(_), Some(&default)) => bank.set(index, Some(c), &[default]),
            (Some(_), None) | (None, _) => bank.set_default(index),
        }
    } else if let Some(value) = value {
        bank.set(index, Some(c), &[value]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use strobe_scene::scene::SceneDef;

    fn bank(count: usize) -> Result<ControlBank> {
        let controls: Vec<String> = (0..count)
            .map(|i| format!(r#"{{ "NAME": "c{i}", "TYPE": "slider" }}"#))
            .collect();
        let json = format!(r#"{{ "CONTROLS": [{}] }}"#, controls.join(","));
        Ok(ControlBank::new(SceneDef::parse(&json, "t")?.controls)?)
    }

    #[test]
    fn the_fallback_strip_shows_the_first_controls_in_declaration_order() -> Result<()> {
        let bank = bank(10)?;
        assert_eq!(pick(&bank, 4), vec![0, 1, 2, 3], "first four");
        assert_eq!(
            pick(&bank, 99),
            (0..10).collect::<Vec<_>>(),
            "all there are"
        );
        assert!(pick(&bank, 0).is_empty(), "none asked for");
        Ok(())
    }

    #[test]
    fn resetting_a_card_on_one_colour_channel_leaves_the_others_alone() -> Result<()> {
        let json = r#"{ "CONTROLS": [ { "NAME": "tint", "TYPE": "color", "DEFAULT": [0.2, 0.4, 0.6] } ] }"#;
        let mut bank = ControlBank::new(SceneDef::parse(json, "t")?.controls)?;
        bank.set(0, None, &[0.9, 0.9, 0.9]);
        // A double-click on the bar of a card driving red.
        write_rail(&mut bank, 0, Some(0), true, None);
        let target = bank.target(0).copied().unwrap_or_default();
        assert!(
            (target[0] - 0.2).abs() < 1e-6,
            "red is back to its default: {target:?}"
        );
        assert!(
            (target[1] - 0.9).abs() < 1e-6 && (target[2] - 0.9).abs() < 1e-6,
            "green and blue, which the card does not drive, are untouched: {target:?}"
        );
        Ok(())
    }

    #[test]
    fn cards_are_separate_id_scopes_so_their_bars_do_not_share_an_id() {
        let ctx = egui::Context::default();
        let theme = crate::palette::fallback().clone();
        let mut scopes = Vec::new();
        let raw = crate::ui::testing::input(Vec2::new(600.0, 200.0), Vec::new());
        let _ = crate::ui::testing::run(&ctx, raw, |ui| {
            for salt in [1_u32, 2] {
                frame(ui, &theme, None, 100.0, ("macro-card", salt), |ui, _| {
                    scopes.push(ui.scope_id().with(("bar", (0_usize, 0_usize))));
                });
            }
        });
        assert_eq!(scopes.len(), 2, "two cards drawn");
        assert_ne!(
            scopes.first(),
            scopes.get(1),
            "two cards on one control index get different bar ids"
        );
    }

    /// A bank with one slider over 0..10, default 5.
    fn slider_bank() -> Result<ControlBank> {
        let json = r#"{ "CONTROLS": [ { "NAME": "swirl", "TYPE": "slider", "MIN": 0, "MAX": 10, "DEFAULT": 5 } ] }"#;
        Ok(ControlBank::new(SceneDef::parse(json, "t")?.controls)?)
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// One pass of a card's control at `time`; returns the bar's rect.
    fn run_card(
        ctx: &egui::Context,
        bank: &mut ControlBank,
        time: f64,
        events: Vec<egui::Event>,
    ) -> Rect {
        let theme = crate::palette::fallback().clone();
        let mut view = UiState::ephemeral();
        let mut rect = Rect::NOTHING;
        let mut raw = crate::ui::testing::input(Vec2::new(400.0, 200.0), events);
        raw.time = Some(time);
        let _ = crate::ui::testing::run(ctx, raw, |ui| {
            let response = frame(
                ui,
                &theme,
                None,
                300.0,
                ("macro-card", 1_u32),
                |ui, width| {
                    control_body(ui, &theme, bank, (0, None), width, (&mut view, None));
                },
            );
            rect = response.rect;
        });
        rect
    }

    #[test]
    fn a_cards_bar_drags_relatively_and_a_double_click_resets_it() -> Result<()> {
        let ctx = egui::Context::default();
        let mut bank = slider_bank()?;
        bank.set(0, Some(0), &[2.0]);
        let card = run_card(&ctx, &mut bank, 0.0, Vec::new());
        // The bar fills the test card's top (no header here); take hold far right of
        // the value and move left a little: no jump to the pointer.
        let y = card.top() + 20.0;
        let mut at = egui::pos2(card.left() + card.width() * 0.9, y);
        let _ = run_card(
            &ctx,
            &mut bank,
            0.0,
            vec![egui::Event::PointerMoved(at), button(at, true)],
        );
        let mut time = 0.0;
        for _ in 0..8 {
            time += 0.016;
            at.x -= 4.0;
            let _ = run_card(&ctx, &mut bank, time, vec![egui::Event::PointerMoved(at)]);
        }
        let _ = run_card(&ctx, &mut bank, time + 0.016, vec![button(at, false)]);
        let held = bank.target(0).copied().unwrap_or_default()[0];
        assert!(
            held < 2.0 && held > 0.0,
            "a drag left moved 2.0 down by the drag, not to the pointer at 90%: {held}"
        );
        // A double click puts the default back.
        let on = egui::pos2(card.center().x, y);
        let mut time = 1.0;
        for _ in 0..2 {
            let _ = run_card(
                &ctx,
                &mut bank,
                time,
                vec![egui::Event::PointerMoved(on), button(on, true)],
            );
            let _ = run_card(&ctx, &mut bank, time + 0.04, vec![button(on, false)]);
            time += 0.1;
        }
        let back = bank.target(0).copied().unwrap_or_default()[0];
        assert!((back - 5.0).abs() < 1e-4, "reset to the default: {back}");
        Ok(())
    }

    #[test]
    fn a_few_cells_share_the_whole_strip() {
        let gap = 8.0;
        let three = cell_width(1580.0, gap, 3);
        assert!(
            (three * 3.0 + gap * 2.0 - 1580.0).abs() < 1e-3,
            "{three}: three cards in a 1600 window span the strip"
        );
        let two = cell_width(600.0, gap, 2);
        assert!(
            two > CELL_WIDTH && (two * 2.0 + gap - 600.0).abs() < 1e-3,
            "{two}: two share 600"
        );
        assert!(
            (cell_width(300.0, gap, 6) - CELL_WIDTH).abs() < f32::EPSILON,
            "more than fit keep the narrowest width and scroll"
        );
        assert!(
            (cell_width(f32::NAN, gap, 3) - CELL_WIDTH).abs() < f32::EPSILON,
            "nonsense width"
        );
    }

    #[test]
    fn a_wider_window_shows_more_fallback_cells_up_to_the_cap() {
        let gap = 8.0;
        let at = |w: f32| cells_that_fit(w, gap);
        assert_eq!(at(0.0), 1, "never zero cells");
        assert_eq!(at(f32::NAN), 1, "nonsense width");
        assert!(at(500.0) < at(900.0), "more room, more cells");
        assert_eq!(at(10_000.0), MAX_MACROS, "capped");
        assert!(
            at(1280.0 - 60.0 - 300.0) >= 4,
            "1280 with the inspector open still shows four cells"
        );
    }
}

// ============================================================================
// Module:       strobe_app::ui::band_window
// Description:  The frequency window of Settings' Audio page: its quick picks
//               and its two edges, dragged over the live spectrum.
//
// Dependencies: egui; strobe-audio (Window, log_axis); super::{form, model,
//               theme, widgets}
// ============================================================================

//! Setting the frequency window (D1332).
//!
//! The window is drawn where it listens: over the sound arriving now, by
//! octaves. Its edges are dragged, or the whole of it from anywhere inside;
//! a press outside brings the nearer edge there. Each edge is also a slider
//! to the keyboard and to a screen reader. The bar across the inside is how
//! loud the window is, and the inside lights up on its hits, so a person sees
//! what a control set to it will do before setting one.
//!
//! The numbers beside the title are the edges really heard: a spectrum comes
//! in steps, and a window narrower than one is a step wide (D1330).

use super::form::{self, Row};
use super::model::{Action, AudioPanel};
use super::theme::{self, SPACE_XS};
use super::widgets;
use crate::palette::Palette;
use egui::{CornerRadius, Rect, Sense, Stroke, Ui};
use strobe_audio::window::{Edge, Pick, Window};

/// The row's title, also its entry in Settings' search.
pub const WINDOW: &str = "Frequency window";

/// The spectrum's height, in points.
const HEIGHT: f32 = 112.0;

/// How far from an edge a press still takes hold of it, in points: outward
/// a finger's reach, inward less, so a narrow window can be moved whole.
const REACH: (f32, f32) = (12.0, 5.0);

/// The columns the spectrum is drawn in.
const COLUMNS: usize = 160;

/// How far one arrow press moves an edge, as a share of the axis: about a
/// tenth of an octave. Shift is a tenth of it and Ctrl ten times.
const NUDGE: f32 = 0.01;

/// The lines behind the spectrum.
const GRID: [(f32, &str); 3] = [(100.0, "100"), (1_000.0, "1k"), (10_000.0, "10k")];

/// A frequency as the page writes it.
fn hertz(hz: f32) -> String {
    if hz < 1_000.0 {
        format!("{hz:.0} Hz")
    } else {
        format!("{:.1} kHz", hz / 1_000.0)
    }
}

/// Draws the group.
pub fn show(ui: &mut Ui, theme: &Palette, audio: &AudioPanel<'_>, actions: &mut Vec<Action>) {
    form::group(ui, theme, WINDOW, |group| {
        group.row(
            Row::new(WINDOW).description(
                "A band of your own beside the five. A control follows it when its Band is \
                 set to Window (right-click a control, React to the music). It changes \
                 nothing else a scene hears.",
            ),
            |ui| {
                let (low, high) = audio.window.heard(audio.sample_rate);
                ui.label(format!("{} to {}", hertz(low), hertz(high)));
            },
        );
        group.block(|ui| {
            ui.horizontal_wrapped(|ui| {
                super::cache::spacing(ui, egui::Vec2::splat(SPACE_XS), None);
                for pick in Pick::ALL {
                    let pressed = if pick.window() == audio.window {
                        widgets::primary_button(ui, theme, pick.label())
                    } else {
                        widgets::button(ui, theme, None, pick.label())
                    };
                    if pressed.clicked() {
                        actions.push(Action::SetAudioWindow(pick.window()));
                    }
                }
            });
            ui.add_space(SPACE_XS);
            if let Some(window) = spectrum(ui, theme, audio) {
                actions.push(Action::SetAudioWindow(window));
            }
        });
    });
}

/// What a drag holds, and the window it started from: the move is measured
/// from there, so an edge that met its end stays under the pointer.
#[derive(Clone, Copy)]
struct Held {
    grip: Grip,
    from: Window,
}

#[derive(Clone, Copy)]
enum Grip {
    Edge(Edge),
    Whole,
}

/// The spectrum with the window on it. Returns the window it was dragged to.
fn spectrum(ui: &mut Ui, theme: &Palette, audio: &AudioPanel<'_>) -> Option<Window> {
    let size = egui::vec2(ui.available_width().max(48.0), HEIGHT);
    let (rect, whole) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let whole = whole.on_hover_text("Drag an edge, or the window from inside");
    let window = audio.window;
    let mut set = None;

    let x_of = |place: f32| rect.left() + place * rect.width();
    let held_id = whole.id.with("held");
    let pressed = ui.input(|input| input.pointer.press_origin());
    if whole.drag_started()
        && let Some(at) = pressed
    {
        let [low, high] = window.places().map(x_of);
        let grip = if at.x < low + REACH.1 && at.x > low - REACH.0 {
            Grip::Edge(Edge::Low)
        } else if at.x > high - REACH.1 && at.x < high + REACH.0 {
            Grip::Edge(Edge::High)
        } else if at.x > low && at.x < high {
            Grip::Whole
        } else {
            Grip::Edge(if at.x < low { Edge::Low } else { Edge::High })
        };
        ui.data_mut(|data| data.insert_temp(held_id, Held { grip, from: window }));
    }
    if whole.dragged()
        && let Some(held) = ui.data(|data| data.get_temp::<Held>(held_id))
        && let Some(by) = whole.total_drag_delta()
        && let Some(at) = pressed
    {
        let by = by.x / rect.width();
        set = Some(match held.grip {
            Grip::Whole => held.from.moved(by),
            Grip::Edge(edge) => {
                let [low, high] = held.from.places();
                let start = match edge {
                    Edge::Low => low,
                    Edge::High => high,
                };
                // Taken by its grip it moves with the pointer; pressed
                // beyond it, it comes to the pointer.
                let near = (at.x - x_of(start)).abs() <= REACH.0;
                let start = if near {
                    start
                } else {
                    (at.x - rect.left()) / rect.width()
                };
                held.from.with_edge(edge, start + by)
            }
        });
    }
    if whole.clicked()
        && let Some(at) = whole.interact_pointer_pos()
    {
        let place = (at.x - rect.left()) / rect.width();
        let [low, high] = window.places();
        if place < low {
            set = Some(window.with_edge(Edge::Low, place));
        } else if place > high {
            set = Some(window.with_edge(Edge::High, place));
        }
    }

    paint(ui, theme, audio, rect);
    for edge in [Edge::Low, Edge::High] {
        if let Some(place) = handle(ui, theme, rect, whole.id, window, edge) {
            set = Some(window.with_edge(edge, place));
        }
    }
    set.filter(|to| *to != window)
}

/// One edge's grip, which the keyboard and a screen reader move as a slider.
/// Returns the place asked for.
fn handle(
    ui: &Ui,
    theme: &Palette,
    rect: Rect,
    id: egui::Id,
    window: Window,
    edge: Edge,
) -> Option<f32> {
    let [low, high] = window.places();
    let (place, hz, name) = match edge {
        Edge::Low => (low, window.low(), "Low edge of the frequency window"),
        Edge::High => (high, window.high(), "High edge of the frequency window"),
    };
    let x = rect.left() + place * rect.width();
    let grip = Rect::from_center_size(egui::pos2(x, rect.center().y), egui::vec2(6.0, 28.0));
    // The pointer is the spectrum's: this one is for the focus and the shape
    // of the cursor.
    let response = ui
        .interact(
            grip.expand2(egui::vec2(REACH.1, HEIGHT / 2.0)),
            id.with(name),
            Sense::focusable_noninteractive(),
        )
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    widgets::keep_in_view(&response);
    let painter = ui.painter_at(rect.expand(4.0));
    painter.vline(
        x,
        rect.y_range(),
        Stroke::new(2.0, theme::rgb(theme.accent)),
    );
    painter.rect_filled(grip, CornerRadius::same(3), theme::rgb(theme.accent));
    if response.has_focus() {
        painter.rect_stroke(
            grip.expand(3.0),
            CornerRadius::same(5),
            Stroke::new(widgets::FOCUS_RING, theme::rgb(theme.text)),
            egui::StrokeKind::Inside,
        );
    }
    widgets::describe_slider(&response, true, name, f64::from(hz));
    widgets::declare_bar(
        ui,
        response.id,
        (f64::from(Window::LOWEST), f64::from(Window::HIGHEST)),
        f64::from(hz * 0.07),
    );
    let mut step = match widgets::bar_request(ui, response.id) {
        Some(widgets::BarRequest::Set(to)) => return Some(Window::place(to as f32)),
        Some(widgets::BarRequest::Up) => 1.0,
        Some(widgets::BarRequest::Down) => -1.0,
        None => 0.0,
    };
    if response.has_focus() {
        use egui::Key::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp};
        step += ui.input(|input| {
            let pressed = |key| f32::from(input.key_pressed(key));
            let size = if input.modifiers.shift {
                0.1
            } else if input.modifiers.command {
                10.0
            } else {
                1.0
            };
            size * (pressed(ArrowRight) + pressed(ArrowUp)
                - pressed(ArrowLeft)
                - pressed(ArrowDown))
        });
    }
    (step != 0.0).then_some(place + step * NUDGE)
}

/// The sound now, the lit window, and how loud it is in there.
fn paint(ui: &Ui, theme: &Palette, audio: &AudioPanel<'_>, rect: Rect) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        CornerRadius::same(theme::RADIUS),
        theme::rgb(theme.app),
    );
    let x_of = |hz: f32| rect.left() + Window::place(hz) * rect.width();
    let [level, hit] = audio.window_now.map(|value| {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    });
    let (low, high) = (x_of(audio.window.low()), x_of(audio.window.high()));
    let inside = Rect::from_x_y_ranges(low..=high, rect.y_range());
    painter.rect_filled(
        inside,
        CornerRadius::ZERO,
        theme::translucent(theme.accent, (36.0 + 90.0 * hit) as u8),
    );
    let font = theme::caption_font();
    for (hz, words) in GRID {
        let x = x_of(hz);
        painter.vline(x, rect.y_range(), Stroke::new(1.0, theme::rgb(theme.grid)));
        painter.text(
            egui::pos2(x - 3.0, rect.top() + 2.0),
            egui::Align2::RIGHT_TOP,
            words,
            font.clone(),
            theme::rgb(theme.text_muted),
        );
    }

    // The log-frequency channel, laid on this axis.
    let (from, to) = strobe_audio::log_axis(audio.sample_rate);
    let last = audio.spectrum.len().saturating_sub(1);
    let span = (to / from).ln();
    let mut mesh = egui::Mesh::default();
    mesh.reserve_triangles(COLUMNS * 2);
    mesh.reserve_vertices(COLUMNS * 4);
    let step = 1.0 / COLUMNS as f32;
    for column in 0..COLUMNS {
        let place = column as f32 * step;
        let hz = Window::at(place + 0.5 * step);
        let along = (hz / from).ln() / span;
        if !(0.0..=1.0).contains(&along) {
            continue;
        }
        let height = audio
            .spectrum
            .get((along * last as f32) as usize)
            .map_or(0.0, |texel| texel[1].clamp(0.0, 1.0));
        let left = rect.left() + place * rect.width();
        let bar = Rect::from_min_max(
            egui::pos2(left, rect.bottom() - height * (rect.height() - 14.0)),
            egui::pos2(left + step * rect.width() - 1.0, rect.bottom()),
        );
        let lit = (low..=high).contains(&bar.center().x);
        let colour = if lit {
            theme.accent
        } else {
            theme.control_hover
        };
        mesh.add_colored_rect(bar, theme::rgb(colour));
    }
    painter.add(mesh);
    let y = rect.bottom() - level * (rect.height() - 14.0);
    painter.hline(low..=high, y, Stroke::new(2.0, theme::rgb(theme.text)));
    painter.rect_stroke(
        rect,
        CornerRadius::same(theme::RADIUS),
        Stroke::new(1.0, theme::rgb(theme.border)),
        egui::StrokeKind::Inside,
    );
}

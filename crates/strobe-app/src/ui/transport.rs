// ============================================================================
// Module:       strobe_app::ui::transport
// Description:  The strip under the preview: previous, hold, next, the cue
//               state, the tempo and the blackout, then the macros.
//
// Dependencies: egui; strobe-io (BankId); super::{model, theme, widgets,
//               macros, icon, inspector, reactions}, crate::{icon, workspace}
// ============================================================================

//! The transport and cue strip (UI_IMPLEMENTATION_PLAN section 13).
//!
//! ```text
//! [PREV] [HOLD] [NEXT]   NOW <scene>   NEXT <scene>   00:41   128 BPM   [BLACKOUT]
//! [ macro ][ macro ][ macro ][ macro ][ macro ][ macro ]
//! ```
//!
//! The strip answers: what is happening, what happens next, how long it has
//! been, and what immediate action is available. It does not edit a
//! playlist.
//!
//! ## What is wired, and what is not
//!
//! The strip has two modes, and says which it is in (D135, D156):
//!
//! **With a playlist loaded** it is the cue transport:
//!
//! - **Prev / Next** go to the previous and next playable cue, and "NEXT"
//!   names the cue a press would go to (`cue order`).
//! - **Hold** freezes the cue's clock (Space). It latches: filled in the
//!   accent colour, with `HELD` beside the time, until pressed again.
//! - **Time** is the cue's remaining time as a countdown (`-1:23`), or its
//!   elapsed time (`+0:41`) for a cue only a person ends. During a
//!   transition it says how far along it is.
//!
//! **With no playlist** the strip is honest about it rather than faking one:
//!
//! - **Prev / Next** step through the library in its sorted order, skipping
//!   scenes known to be broken. "NEXT" on the strip names what a press would
//!   load, and the strip says `library order` beside it.
//! - **Hold** is drawn as unavailable, with a tooltip that says why. Space
//!   shows a notice instead of doing nothing silently.
//! - **Time** is the playing scene's clock, not a cue's remaining time, and
//!   is labelled as such.
//! - **Blackout** is real: the shown output goes black, the preview keeps
//!   showing the scene (the operator must still see it), and the scene
//!   clock keeps running (OPEN_QUESTIONS: whether blackout should pause it).
//!   It is outlined in the danger colour, fills when on, and says
//!   `BLACKOUT ON` in words.

use super::macros;
use super::model::{Action, CueTransport, Model};
use super::reactions::{self, Ask};
use super::theme::{self, SPACE_MD, SPACE_SM, SPACE_XS};
use super::widgets::{self, Look};
use crate::icon::Icon;
use crate::palette::Palette;
use crate::workspace::Pane;
use egui::{Align, Layout, Sense, Ui, Vec2};
use strobe_io::target::BankId;

/// The height of the whole strip: the transport row, a gap, and the macros.
pub const HEIGHT: f32 = theme::TRANSPORT_BUTTON
    + macros::STRIP_HEIGHT
    // The panel's own top and bottom margins, the gap between the rows, and
    // the item spacing egui adds around it: measured against a screenshot,
    // the strip was eight points short without them.
    + 2.0 * SPACE_SM
    + SPACE_SM
    + 2.0 * SPACE_XS;

// The strip must hold both rows; checked when the crate is compiled.
const _: () = assert!(
    HEIGHT >= theme::TRANSPORT_BUTTON + macros::STRIP_HEIGHT,
    "the transport strip is shorter than its two rows"
);

/// Below this width the strip drops the NEXT name and keeps the essentials:
/// previous, next, the scene, blackout (UI_RESEARCH_ADDENDUM section 9).
const NARROW: f32 = 900.0;

/// The room kept for the NOW name before the clock and BPM are drawn.
const CUE_ROOM: f32 = 72.0;

/// The room right of Next a narrow strip must have to show Back, as an icon
/// (D1172): BLACKOUT, the clock and the start of the NOW name keep theirs.
const BACK_ROOM: f32 = 330.0;

/// The room the widest caption (`REMAINING`) needs at that size.
const CAPTION_WIDTH: f32 = 68.0;

/// The BPM reading's font, and the clock's in a narrow strip.
fn reading_font() -> egui::FontId {
    egui::FontId::monospace(15.0)
}

/// The clock's font where there is room: the number a show is run by, read
/// from a step back (D1153). With its caption it fills the row's height.
fn clock_font(narrow: bool) -> egui::FontId {
    if narrow {
        reading_font()
    } else {
        egui::FontId::monospace(20.0)
    }
}

/// `mm:ss` (`h:mm:ss` from an hour) for a number of seconds; `--:--` for nonsense.
pub fn clock(seconds: f32) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "--:--".to_string();
    }
    let total = seconds as u64;
    if total >= 3600 {
        return format!(
            "{}:{:02}:{:02}",
            total / 3600,
            (total / 60) % 60,
            total % 60
        );
    }
    format!("{:02}:{:02}", total / 60, total % 60)
}

/// The cue's time as the strip shows it: `-1:23` left, `+0:41` played,
/// `HELD`, `REC` while control moves are recorded, `FADE 45%` while a
/// transition runs, or the wait for an anchor.
fn cue_time(cue: &CueTransport<'_>) -> String {
    if let Some(wait) = cue.waiting {
        return format!("in {}", clock(wait));
    }
    let base = match cue.remaining {
        Some(left) => format!("-{}", clock(left)),
        None => format!("+{}", clock(cue.elapsed)),
    };
    if cue.held && cue.recording {
        format!("{base} HELD REC")
    } else if cue.held {
        format!("{base} HELD")
    } else if cue.recording {
        format!("{base} REC")
    } else if let Some(progress) = cue.transition {
        format!("{base} FADE {:.0}%", progress * 100.0)
    } else {
        base
    }
}

/// What the time beside the buttons counts, said over it so the sign in
/// front is not all that tells a countdown from a count up (U-29, D926).
pub fn time_caption(cue: Option<&CueTransport<'_>>) -> &'static str {
    match cue {
        None => "SCENE TIME",
        Some(cue) if cue.waiting.is_some() => "STARTS IN",
        Some(cue) if cue.remaining.is_some() => "REMAINING",
        Some(_) => "ELAPSED",
    }
}

/// Draws the strip.
pub fn show(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    egui::Panel::bottom("transport")
        .exact_size(HEIGHT)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(theme::rgb(theme.panel))
                .stroke(egui::Stroke::new(1.0, theme::rgb(theme.border)))
                .inner_margin(theme::margin_xy(SPACE_MD, SPACE_SM)),
        )
        .show(ui, |ui| {
            let narrow = ui.ctx().content_rect().width() < NARROW;
            transport_row(ui, model, theme, narrow, actions);
            ui.add_space(SPACE_SM);
            let asked = macros::strip(
                ui,
                theme,
                macros::Strip {
                    scene: model.controls.as_deref_mut(),
                    meta: model.meta.as_deref_mut(),
                    remote: &mut *model.remote.remote,
                    presets: model.remote.presets,
                    view: &mut *model.ui,
                },
                actions,
            );
            if let Some((bank, ask)) = asked {
                react(model, bank, ask, actions);
            }
        });
}

/// Does what a macro card's menu asked of its control's reaction (D1225).
/// The editor is under the control's row, so asking for it goes there: the
/// Controls page, the live scene's side of it, and nothing filtered out.
fn react(model: &mut Model<'_>, bank: BankId, ask: Ask, actions: &mut Vec<Action>) {
    let scene = super::inspector::live_scene_key(model);
    let ui = &mut *model.ui;
    let found = match bank {
        BankId::Scene => model.controls.as_deref_mut(),
        BankId::Meta => model.meta.as_deref_mut(),
    };
    let Some(found) = found else { return };
    match ask {
        Ask::Open { .. } => {
            ui.panes.open(Pane::Controls);
            if bank == BankId::Scene {
                ui.control_filter.clear();
                ui.control_changed_only = false;
                if model.staged_controls.is_some() {
                    actions.push(Action::DeckControls(false));
                }
            }
        }
        // One Undo away from a slip, as a row's is; the output's controls
        // have none (U-20).
        Ask::Stop(_) if bank == BankId::Scene => ui.control_undo.push(scene, found),
        Ask::Stop(_) | Ask::Close => {}
    }
    reactions::answer(Some(ask), found, &mut ui.reacting);
}

fn transport_row(
    ui: &mut Ui,
    model: &mut Model<'_>,
    theme: &Palette,
    narrow: bool,
    actions: &mut Vec<Action>,
) {
    let t = model.transport;
    ui.horizontal(|ui| {
        ui.set_height(theme::TRANSPORT_BUTTON);

        let step = if t.can_step {
            Look::Normal
        } else {
            Look::Unavailable
        };
        let step_tip = |name: &str, key: &str| {
            if t.cue.is_some() {
                format!("{name} cue in the playlist ({key})")
            } else if t.can_step {
                format!("{name} scene in the library ({key})")
            } else {
                "There is only one scene in the library".to_string()
            }
        };
        if widgets::transport_button(ui, theme, Icon::Prev, step, &step_tip("Previous", "Left"))
            .clicked()
        {
            actions.push(Action::PrevScene);
        }
        match t.cue {
            Some(cue) => {
                let look = if cue.held { Look::Active } else { Look::Normal };
                let tip = if cue.held {
                    "Held: the cue's clock is frozen. Press to release (Space)"
                } else {
                    "Hold the cue: freeze its clock so it does not end (Space)"
                };
                if widgets::transport_button(ui, theme, Icon::Hold, look, tip).clicked() {
                    actions.push(Action::ToggleHold);
                }
            }
            None => {
                // No cue list: drawn as absent, and says why.
                let hold = widgets::transport_button(
                    ui,
                    theme,
                    Icon::Hold,
                    Look::Unavailable,
                    "Hold needs a playlist: open one in Playlist.",
                );
                // A screen reader gets the short name, not the reminder (U-10, D999).
                ui.ctx().accesskit_node_builder(hold.id, |node| {
                    node.set_label("Hold (needs a playlist)");
                });
            }
        }
        if widgets::transport_button(ui, theme, Icon::Next, step, &step_tip("Next", "Right"))
            .clicked()
        {
            actions.push(Action::NextScene);
        }
        // The cue commands the Playlist pane has, one press from the strip
        // while a show is loaded (U-23, D925).
        if t.cue.is_some() && !narrow {
            ui.add_space(SPACE_XS);
            if widgets::button(ui, theme, None, "+30 s")
                .on_hover_text("Give the current cue 30 more seconds (E)")
                .clicked()
            {
                actions.push(Action::ExtendCue);
            }
        }
        // With no show, the same place holds the way out of a wrong click:
        // the scene it replaced (D1153).
        if let Some(back) = t.back.filter(|_| t.cue.is_none())
            && (!narrow || ui.available_width() >= BACK_ROOM)
        {
            const WHAT: &str = "Back: load the scene before this one, with its controls as they were";
            let clicked = if narrow {
                widgets::icon_button(ui, theme, Icon::Reset, WHAT).clicked()
            } else {
                ui.add_space(SPACE_XS);
                let button = widgets::button(ui, theme, Some(Icon::Reset), "Back");
                if button.hovered() {
                    super::help::say(WHAT);
                }
                super::help::tooltip_with(button, || {
                    format!("Back to {back}, with its controls as they were")
                })
                .clicked()
            };
            if clicked {
                actions.push(Action::BackToScene);
            }
        }
        ui.add_space(SPACE_SM);

        // Right side first, so the cue text gets what is left.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let tip = if t.blackout {
                "Bring the output back (B)"
            } else {
                "Black out the output (B). The preview keeps showing the scene."
            };
            if widgets::blackout_button(ui, theme, t.blackout, tip).clicked() {
                actions.push(Action::SetBlackout(!t.blackout));
            }
            ui.add_space(SPACE_SM);
            let bpm = if model.audio.bpm > 0.0 {
                format!("{:.0} BPM", model.audio.bpm)
            } else {
                "-- BPM".to_string()
            };
            let (time, tip) = match t.cue {
                Some(cue) => (
                    cue_time(&cue),
                    "The current cue: a countdown to its end (-1:23), or time played (+0:41) \
                     for a cue only you end. HELD means its clock is frozen; REC, that your control moves are \
                     being recorded into it.",
                ),
                None => (
                    clock(t.scene_time),
                    "Time since the scene started. (There is no playlist, so this is not a cue's remaining time.)",
                ),
            };
            // In a narrow strip the readings give way, BPM first, so they
            // are never drawn over the buttons and NOW (U-09, T480 Task 35:
            // a 480-pixel portrait window). The title bar reads BPM too.
            let width = |ui: &Ui, text: &str, font: egui::FontId| {
                ui.painter()
                    .layout_no_wrap(text.to_owned(), font, theme::rgb(theme.text))
                    .size()
                    .x
                    + SPACE_SM
            };
            let caption = time_caption(t.cue.as_ref());
            let caption_font = theme::caption_font();
            let caption_width = CAPTION_WIDTH;
            let time_width = width(ui, &time, clock_font(narrow)).max(caption_width);
            let bpm_width = super::tempo::readout_width(ui, theme, &bpm, &reading_font());
            let show_bpm =
                ui.available_width() >= bpm_width + SPACE_SM + time_width + CUE_ROOM;
            if show_bpm {
                super::tempo::readout(ui, theme, model, &bpm, reading_font(), bpm_width, actions);
                ui.add_space(SPACE_SM);
            }
            if ui.available_width() >= time_width + CUE_ROOM {
                // A fixed width, or the column would take all that is left
                // and the NOW name would have none.
                let size = Vec2::new(time_width, theme::TRANSPORT_BUTTON);
                ui.allocate_ui_with_layout(size, Layout::top_down(Align::Max), |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(
                        egui::RichText::new(caption)
                            .font(caption_font)
                            .color(theme::rgb(theme.text_muted)),
                    );
                    ui.label(
                        egui::RichText::new(time)
                            .font(clock_font(narrow))
                            .color(theme::rgb(if t.cue.is_some_and(|cue| cue.recording) {
                                theme.danger
                            } else {
                                theme.text
                            })),
                    )
                    .on_hover_text(tip);
                });
                ui.add_space(SPACE_SM);
            }
            // Too little room for a name to show: leave NOW out rather
            // than draw an ellipsis.
            if ui.available_width() >= CUE_ROOM {
                cue_text(ui, model, theme, narrow);
            }
        });
    });
}

/// NOW and NEXT, truncated to the room that is left.
fn cue_text(ui: &mut Ui, model: &Model<'_>, theme: &Palette, narrow: bool) {
    let t = model.transport;
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(width.max(0.0), theme::TRANSPORT_BUTTON),
        Sense::hover(),
    );
    let painter = ui.painter();
    let label_font = theme::caption_font();
    let name_font = egui::FontId::new(15.0, egui::FontFamily::Proportional);
    let now_font = egui::FontId::new(
        if narrow { 15.0 } else { 18.0 },
        egui::FontFamily::Proportional,
    );

    // NOW: a small label over the scene name, with its identity swatch.
    let swatch = rect.left_center() + Vec2::new(4.0, 0.0);
    match t.now {
        Some(name) => {
            painter.circle_filled(swatch, 4.0, theme::rgb(widgets::scene_colour(theme, name)));
        }
        None => {
            painter.circle_stroke(
                swatch,
                4.0,
                egui::Stroke::new(1.0, theme::rgb(theme.text_faint)),
            );
        }
    }
    let x = rect.left() + SPACE_MD + SPACE_XS;
    let half = if narrow || t.next.is_none() {
        rect.width()
    } else {
        rect.width() * 0.58
    };
    painter.text(
        egui::pos2(x, rect.top() + 6.0),
        egui::Align2::LEFT_CENTER,
        "NOW",
        label_font.clone(),
        theme::rgb(theme.text_muted),
    );
    let now = t.now.unwrap_or("No scene playing");
    let colour = if t.now.is_some() {
        theme.text
    } else {
        theme.text_faint
    };
    let galley = widgets::truncated(
        ui,
        now,
        now_font,
        colour,
        half - SPACE_MD - SPACE_LG_AND_A_BIT,
    );
    ui.painter().galley(
        egui::pos2(x, rect.bottom() - galley.size().y - 1.0),
        galley,
        theme::rgb(colour),
    );

    if !narrow && let Some(next) = t.next {
        let nx = rect.left() + half;
        let painter = ui.painter();
        painter.text(
            egui::pos2(nx, rect.top() + 6.0),
            egui::Align2::LEFT_CENTER,
            if t.cue.is_some() {
                "NEXT  (cue order)"
            } else if t.browsed {
                "NEXT  (as listed)"
            } else {
                "NEXT  (library order)"
            },
            label_font,
            theme::rgb(theme.text_muted),
        );
        let room = rect.right() - nx - SPACE_SM;
        let galley = widgets::truncated(ui, next, name_font, theme.text_muted, room);
        let used = galley.size().x;
        let y = rect.bottom() - galley.size().y - 1.0;
        ui.painter()
            .galley(egui::pos2(nx, y), galley, theme::rgb(theme.text_muted));
        // The cue's note, after the name, in what room is left (P-15).
        if let Some(note) = t.next_note
            && room - used > NOTE_ROOM
        {
            let note_font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
            let galley = widgets::truncated(
                ui,
                note,
                note_font,
                theme.text_faint,
                room - used - SPACE_MD,
            );
            let at = egui::pos2(nx + used + SPACE_MD, rect.bottom() - galley.size().y - 2.0);
            ui.painter()
                .galley(at, galley, theme::rgb(theme.text_faint));
        }
    }
    if let Some(note) = t.next_note {
        response.on_hover_text(format!("Next cue's note: {note}"));
        return;
    }
    response.on_hover_text(if t.cue.is_some() {
        "The playlist's current and next cue. Open Playlist for the whole timeline."
    } else {
        "Scenes step in the order the library shows them. Open a playlist for cues, NEXT and remaining time."
    });
}

/// Room a note needs beside the next cue's name to be worth drawing.
const NOTE_ROOM: f32 = 60.0;

/// Room the NOW column keeps free of its swatch and padding.
const SPACE_LG_AND_A_BIT: f32 = theme::SPACE_LG + SPACE_XS;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_reads_minutes_and_seconds() {
        assert_eq!(clock(0.0), "00:00");
        assert_eq!(clock(41.9), "00:41");
        assert_eq!(clock(70.0), "01:10");
        assert_eq!(clock(3599.0), "59:59");
        assert_eq!(clock(3600.0), "1:00:00", "an hour shows hours");
        assert_eq!(clock(6000.0), "1:40:00", "not wrapped at 100 minutes");
    }

    fn cue(remaining: Option<f32>) -> CueTransport<'static> {
        CueTransport {
            index: 0,
            total: 3,
            section: "s",
            elapsed: 41.0,
            remaining,
            held: false,
            recording: false,
            transition: None,
            waiting: None,
        }
    }

    #[test]
    fn a_timed_cue_counts_down_and_a_manual_one_counts_up() {
        assert_eq!(cue_time(&cue(Some(83.0))), "-01:23");
        assert_eq!(cue_time(&cue(None)), "+00:41");
    }

    #[test]
    fn hold_and_transitions_are_said_in_words() {
        let recording = CueTransport {
            recording: true,
            ..cue(Some(10.0))
        };
        assert!(
            cue_time(&recording).ends_with(" REC"),
            "recording: {}",
            cue_time(&recording)
        );
        let held = CueTransport {
            held: true,
            ..cue(Some(10.0))
        };
        assert_eq!(cue_time(&held), "-00:10 HELD");
        let fading = CueTransport {
            transition: Some(0.456),
            ..cue(Some(10.0))
        };
        assert_eq!(cue_time(&fading), "-00:10 FADE 46%");
        let waiting = CueTransport {
            waiting: Some(125.0),
            ..cue(None)
        };
        assert_eq!(cue_time(&waiting), "in 02:05");
    }

    #[test]
    fn the_time_says_what_it_counts() {
        assert_eq!(time_caption(None), "SCENE TIME", "no playlist");
        assert_eq!(time_caption(Some(&cue(Some(83.0)))), "REMAINING", "timed");
        assert_eq!(time_caption(Some(&cue(None))), "ELAPSED", "manual");
        let waiting = CueTransport {
            waiting: Some(5.0),
            ..cue(None)
        };
        assert_eq!(time_caption(Some(&waiting)), "STARTS IN", "anchored wait");
    }

    #[test]
    fn the_clock_survives_nonsense() {
        assert_eq!(clock(f32::NAN), "--:--");
        assert_eq!(clock(-3.0), "--:--");
        assert_eq!(clock(f32::INFINITY), "--:--");
        assert!(
            clock(1.0e9).ends_with(":46:40"),
            "a very long run counts hours instead of wrapping"
        );
    }
}

// ============================================================================
// Module:       strobe_app::ui::assistant
// Description:  The Editor assistant's chat panel: the side panel's Assistant
//               tab, its composer with the pins as chips, the conversation as
//               it streams, and a reply's edits as a diff to accept or
//               discard.
//
// Dependencies: egui; strobe-llm; crate::assistant, crate::llm_settings,
//               crate::editor; super::{ai, model, theme, widgets, help}
// ============================================================================

//! The chat panel (D1360) over the engine of [`crate::assistant`] (D1355).
//!
//! [`ChatUi`] is the panel's state, kept in [`super::state::UiState`].
//! [`ChatUi::tick`] runs once a frame whether or not the panel is drawn, and
//! with nothing in flight it looks at two `Option`s and a length. [`show`]
//! draws the tab.
//!
//! The first Send connects: the settings are read off the UI thread
//! ([`Connector`]), and the message goes when the model's side arrives. A
//! change of provider or model in Settings, or a refused key, connects again,
//! which starts a new conversation.

use super::ai::LlmUi;
use super::model::{Action, Model};
use super::settings::SettingsPage;
use super::theme::{self, SPACE_SM, SPACE_XS};
use super::widgets::{self, Tone};
use crate::assistant::diff::{self, Kind};
use crate::assistant::reply::{REPLACE, SEARCH};
use crate::assistant::{Assistant, Proposal, Reply, Request};
use crate::editor::Doc;
use crate::editor::pins::{Excerpt, Pin, PinId};
use crate::icon::Icon;
use crate::llm_settings::{self, KeyStore, NotSetUp};
use crate::palette::Palette;
use crate::prefs::LlmPref;
use egui::{Key, Ui};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use strobe_llm::Author;

/// The composer's field.
const BOX: &str = "assistant-box";
/// What a screen reader calls it.
const BOX_NAME: &str = "Message to the assistant";
/// The field's lines when empty, and the most it shows before it scrolls.
const BOX_ROWS: (usize, f32) = (2, 6.0);
/// The room beside the field for Send or Stop.
const SEND_ROOM: f32 = 84.0;
/// The height Send or Stop is centred in.
const SEND_HEIGHT: f32 = 40.0;
/// The least height the conversation is worth keeping above the composer;
/// with less, the two scroll as one.
const ROOM: f32 = 72.0;
/// How strongly a changed line of a diff is tinted, of 255.
const DIFF_TINT: u8 = 46;

/// Why there is no model to send to.
#[derive(Debug, thiserror::Error)]
pub enum Unconnected {
    /// Something in Settings > AI is missing.
    #[error(transparent)]
    NotSetUp(#[from] NotSetUp),
    /// The provider could not be set up.
    #[error("{}", llm_settings::plain_words(.0))]
    Provider(#[from] strobe_llm::Error),
}

/// Makes the model's side from the settings. It runs on its own thread, since
/// it reads the credential store.
pub type Connector =
    Arc<dyn Fn(&LlmPref, &dyn KeyStore) -> Result<Box<dyn Author>, Unconnected> + Send + Sync>;

/// The settings' own provider.
fn connector() -> Connector {
    Arc::new(|pref, keys| {
        let config = llm_settings::config(pref, keys)?;
        Ok(strobe_llm::connect(config)?)
    })
}

/// A connection being made, and the message that waits for it.
struct Connecting {
    answer: Receiver<Result<Box<dyn Author>, Unconnected>>,
    request: Request,
    pref: LlmPref,
}

/// What stopped the last Send.
enum Problem {
    /// Something in Settings is missing: the button opens them.
    NotSetUp(String),
    /// Anything else.
    Failed(String),
}

/// One file of a proposal, as drawn.
struct FileDiff {
    file: String,
    lines: Vec<diff::Line>,
}

/// The last reply's edits, waiting for Accept or Discard.
struct Review {
    exchange: usize,
    proposal: Proposal,
    files: Vec<FileDiff>,
}

/// The chat panel's state.
pub struct ChatUi {
    assistant: Assistant,
    connector: Connector,
    connecting: Option<Connecting>,
    /// The settings the model in `assistant` was made with.
    connected: Option<LlmPref>,
    draft: String,
    /// Pins left out of the message being written, and the scene they are
    /// pins of: ids are a document's own.
    left_out: Vec<PinId>,
    left_out_of: PathBuf,
    problem: Option<Problem>,
    review: Option<Review>,
    /// The exchanges whose end has been dealt with.
    seen: usize,
    /// What became of each reply's edits, by exchange.
    outcomes: Vec<(usize, String)>,
    /// Said above the conversation when an earlier one was dropped.
    notice: Option<&'static str>,
    /// How tall the composer was drawn last.
    composer_height: f32,
}

impl Default for ChatUi {
    fn default() -> Self {
        Self {
            assistant: Assistant::default(),
            connector: connector(),
            connecting: None,
            connected: None,
            draft: String::new(),
            left_out: Vec::new(),
            left_out_of: PathBuf::new(),
            problem: None,
            review: None,
            seen: 0,
            outcomes: Vec::new(),
            notice: None,
            composer_height: 0.0,
        }
    }
}

impl std::fmt::Debug for ChatUi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatUi")
            .field("busy", &self.is_busy())
            .field(
                "exchanges",
                &self.assistant.conversation().exchanges().len(),
            )
            .finish_non_exhaustive()
    }
}

/// The compile error showing for `doc`, or why its `scene.json` was refused.
pub fn showing_error<'a>(doc: &'a Doc, failure: Option<(&str, &'a str)>) -> Option<&'a str> {
    failure
        .filter(|(scene, _)| *scene == doc.name)
        .map(|(_, summary)| summary)
        .or_else(|| doc.invalid.as_ref().map(|invalid| invalid.message.as_str()))
}

impl ChatUi {
    /// Connects through `connector` from now on. For tests.
    pub fn use_connector(&mut self, connector: Connector) {
        self.connector = connector;
    }

    /// Whether a connection or a turn has not finished.
    pub fn is_busy(&self) -> bool {
        self.connecting.is_some() || self.assistant.is_busy()
    }

    /// The conversation and the engine.
    pub fn assistant(&self) -> &Assistant {
        &self.assistant
    }

    /// The text in the box.
    pub fn draft(&self) -> &str {
        &self.draft
    }

    /// Takes in what has arrived; call once a frame. `doc` is the Editor's
    /// open scene and `failure` the scene that failed to compile, with why.
    pub fn tick(&mut self, mut doc: Option<&mut Doc>, failure: Option<(&str, &str)>) {
        if self.connecting.is_some() {
            self.take_connection(doc.as_deref_mut(), failure);
        }
        self.assistant.poll();
        let exchanges = self.assistant.conversation().exchanges();
        if exchanges.len() > self.seen && !self.assistant.is_busy() {
            self.seen = exchanges.len();
            let exchange = self.seen - 1;
            match exchanges.last().map(|last| &last.reply) {
                Some(Reply::Done { .. }) => {
                    self.review = doc
                        .as_deref()
                        .and_then(|doc| self.assistant.proposal(doc))
                        .map(|proposal| Review {
                            exchange,
                            files: proposal
                                .files()
                                .iter()
                                .map(|change| FileDiff {
                                    file: change.file.clone(),
                                    lines: diff::hunks(&change.old, &change.new),
                                })
                                .collect(),
                            proposal,
                        });
                }
                // The key may have been replaced since: read it again.
                Some(Reply::Failed {
                    error: strobe_llm::Error::Auth(_),
                    ..
                }) => self.connected = None,
                Some(Reply::Failed { .. } | Reply::Cancelled { .. } | Reply::Streaming { .. })
                | None => {}
            }
        }
    }

    fn take_connection(&mut self, doc: Option<&mut Doc>, failure: Option<(&str, &str)>) {
        let Some(connecting) = &self.connecting else {
            return;
        };
        let answer = match connecting.answer.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(answer) => Some(answer),
            Err(TryRecvError::Disconnected) => None,
        };
        let Some(Connecting { request, pref, .. }) = self.connecting.take() else {
            return;
        };
        match answer {
            Some(Ok(author)) => {
                if !self.assistant.conversation().exchanges().is_empty() {
                    self.notice = Some(
                        "A new conversation: the model has not seen what was said before the \
                         settings or the key changed.",
                    );
                }
                self.assistant.connect(author);
                self.connected = Some(pref);
                self.seen = 0;
                self.outcomes.clear();
                self.review = None;
                match doc {
                    Some(doc) => self.deliver(request, doc, failure),
                    None => self.draft = request.text,
                }
            }
            Some(Err(Unconnected::NotSetUp(missing))) => {
                self.draft = request.text;
                self.problem = Some(Problem::NotSetUp(missing.to_string()));
            }
            Some(Err(error @ Unconnected::Provider(_))) => {
                self.draft = request.text;
                self.problem = Some(Problem::Failed(error.to_string()));
            }
            None => {
                self.draft = request.text;
                self.problem = Some(Problem::Failed(
                    "The connection stopped answering.".to_owned(),
                ));
            }
        }
    }

    /// Hands `request` to the connected model.
    fn deliver(&mut self, request: Request, doc: &Doc, failure: Option<(&str, &str)>) {
        let kept = request.text.clone();
        let error = showing_error(doc, failure);
        match self.assistant.send(request, doc, error) {
            Ok(()) => {
                self.left_out.clear();
                // An offer not taken up is gone with the next message.
                if let Some(review) = self.review.take() {
                    self.outcomes
                        .push((review.exchange, "Changes not accepted.".to_owned()));
                }
            }
            Err(why) => {
                self.draft = kept;
                self.problem = Some(Problem::Failed(format!("Not sent: {why}.")));
            }
        }
    }

    /// Sends what is typed, connecting first when there is no model or the
    /// settings are not the ones it was made with.
    fn send(&mut self, doc: &mut Doc, failure: Option<(&str, &str)>, llm: &LlmUi) {
        if self.is_busy() || self.draft.trim().is_empty() {
            return;
        }
        doc.sync_pins();
        let excerpts: Vec<Excerpt> = doc
            .pins
            .list()
            .iter()
            .filter(|pin| !self.left_out.contains(&pin.id))
            .filter_map(|pin| doc.excerpt(pin.id))
            .collect();
        let request = Request {
            text: std::mem::take(&mut self.draft).trim().to_owned(),
            excerpts,
        };
        self.problem = None;
        self.notice = None;
        if self.connected.as_ref() == Some(&llm.pref) && self.assistant.is_connected() {
            self.deliver(request, doc, failure);
            return;
        }
        let pref = llm.pref.clone();
        let asked = pref.clone();
        let keys = llm.store();
        let connector = Arc::clone(&self.connector);
        let (send, answer) = channel();
        let spawned = std::thread::Builder::new()
            .name("llm-connect".to_owned())
            .spawn(move || {
                // Nobody waits any more once the person has stopped it.
                drop(send.send(connector(&asked, keys.as_ref())));
            });
        match spawned {
            Ok(_) => {
                self.connecting = Some(Connecting {
                    answer,
                    request,
                    pref,
                });
            }
            Err(error) => {
                self.draft = request.text;
                self.problem = Some(Problem::Failed(format!("Could not connect: {error}")));
            }
        }
    }

    /// Stops the connection or the turn in flight.
    fn stop(&mut self) {
        if let Some(connecting) = self.connecting.take() {
            self.draft = connecting.request.text;
        }
        self.assistant.cancel();
    }

    /// Forgets what was said, and the model's side with it.
    fn forget(&mut self) {
        self.stop();
        self.assistant = Assistant::default();
        self.connected = None;
        self.review = None;
        self.problem = None;
        self.notice = None;
        self.seen = 0;
        self.outcomes.clear();
    }

    fn accept(&mut self, doc: &mut Doc) {
        let Some(review) = self.review.take() else {
            return;
        };
        let done = review.proposal.accept(doc);
        let mut said = String::new();
        if !done.written.is_empty() {
            said = format!(
                "Accepted into {}. Not saved yet: Save and reload applies it, and Ctrl+Z in \
                 the code undoes it.",
                done.written.join(", ")
            );
        }
        if !done.stale.is_empty() {
            if !said.is_empty() {
                said.push(' ');
            }
            said.push_str(&format!(
                "Left alone, edited or closed since the reply: {}.",
                done.stale.join(", ")
            ));
        }
        self.outcomes.push((review.exchange, said));
    }

    fn discard(&mut self) {
        if let Some(review) = self.review.take() {
            review.proposal.discard();
            self.outcomes
                .push((review.exchange, "Changes discarded.".to_owned()));
        }
    }
}

/// What the panel's buttons ask for, done after drawing.
#[derive(Default)]
struct Asked {
    send: bool,
    stop: bool,
    forget: bool,
    accept: bool,
    discard: bool,
    settings: bool,
}

/// Draws the Assistant tab.
pub fn show(ui: &mut Ui, model: &mut Model<'_>, theme: &Palette, actions: &mut Vec<Action>) {
    let failure = model.failure.map(|f| (f.scene, f.summary));
    let playing = model.editor.playing_dir;
    let transport = model.transport;
    let Some(doc) = model.editor.doc.as_deref_mut() else {
        widgets::empty_state_with(
            ui,
            theme,
            Icon::Editor,
            "Nothing open",
            "Open a scene in the Editor to ask about its code.",
            |ui| {
                if playing.is_some()
                    && widgets::primary_button(ui, theme, "Open the playing scene").clicked()
                {
                    actions.push(Action::OpenEditor(None));
                }
            },
        );
        return;
    };
    doc.sync_pins();
    let chat = &mut model.ui.chat;
    if chat.left_out_of != doc.dir {
        chat.left_out.clear();
        chat.left_out_of.clone_from(&doc.dir);
    }
    let mut asked = Asked::default();
    let pinned = !doc.pins.is_empty();

    ui.horizontal(|ui| {
        if transport.paused {
            if widgets::button(ui, theme, Some(Icon::Play), "Resume")
                .on_hover_text("Let the scene run again (Ctrl+Shift+Space while typing)")
                .clicked()
            {
                actions.push(Action::TogglePause);
            }
        } else if transport.can_pause
            && widgets::button(ui, theme, Some(Icon::Pause), "Pause")
                .on_hover_text(
                    "Stop the picture while you talk about it (Ctrl+Shift+Space while typing)",
                )
                .clicked()
        {
            actions.push(Action::TogglePause);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let any = !chat.assistant.conversation().exchanges().is_empty() || chat.is_busy();
            ui.add_enabled_ui(any, |ui| {
                if widgets::button(ui, theme, None, "New conversation")
                    .on_hover_text("Forget what has been said; the model starts afresh")
                    .clicked()
                {
                    asked.forget = true;
                }
            });
        });
    });
    ui.add_space(SPACE_XS);

    let body = ui.available_rect_before_wrap();
    if body.height() >= chat.composer_height + ROOM {
        // The composer keeps the foot of the panel, as tall as it was drawn
        // last; the conversation takes what is left above it.
        let split = body.bottom() - chat.composer_height;
        let above = body.with_max_y(split - SPACE_XS);
        ui.scope_builder(egui::UiBuilder::new().max_rect(above), |ui| {
            ui.set_clip_rect(above.intersect(ui.clip_rect()));
            egui::ScrollArea::vertical()
                .id_salt("assistant-conversation")
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .min_scrolled_height(0.0)
                .show(ui, |ui| conversation(ui, chat, pinned, theme));
        });
        let below = body.with_min_y(split);
        ui.scope_builder(egui::UiBuilder::new().max_rect(below), |ui| {
            composer(ui, chat, doc, failure, theme, &mut asked);
            chat.composer_height = ui.min_rect().height();
        });
    } else {
        // A short window: the tab scrolls as one, its foot in view.
        egui::ScrollArea::vertical()
            .id_salt("assistant-short")
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .min_scrolled_height(0.0)
            .show(ui, |ui| {
                conversation(ui, chat, pinned, theme);
                let top = ui.cursor().top();
                composer(ui, chat, doc, failure, theme, &mut asked);
                chat.composer_height = ui.cursor().top() - top;
            });
    }

    if asked.send {
        chat.send(doc, failure, &model.ui.llm);
    }
    if asked.stop {
        chat.stop();
    }
    if asked.accept {
        chat.accept(doc);
    }
    if asked.discard {
        chat.discard();
    }
    if asked.forget {
        chat.forget();
    }
    if asked.settings {
        model.ui.open_settings(SettingsPage::Ai);
    }
}

/// The problem, the pins, the error, the box and Send or Stop.
fn composer(
    ui: &mut Ui,
    chat: &mut ChatUi,
    doc: &Doc,
    failure: Option<(&str, &str)>,
    theme: &Palette,
    asked: &mut Asked,
) {
    let id = egui::Id::unique(BOX);
    // Enter sends and Shift+Enter is the field's own new line, so the plain
    // press is taken before the field sees it.
    if ui.memory(|memory| memory.has_focus(id)) {
        ui.input_mut(|input| {
            input.events.retain(|event| {
                let send = matches!(
                    event,
                    egui::Event::Key {
                        key: Key::Enter,
                        pressed: true,
                        modifiers,
                        ..
                    } if modifiers.is_none()
                );
                asked.send |= send;
                !send
            });
        });
    }

    if let Some(review) = &chat.review {
        verdict(ui, theme, review, asked);
    }
    match &chat.problem {
        Some(Problem::NotSetUp(reason)) => {
            trouble(ui, theme, Tone::Warning, reason);
            if widgets::button(ui, theme, None, "Open AI settings").clicked() {
                asked.settings = true;
            }
        }
        Some(Problem::Failed(why)) => {
            trouble(ui, theme, Tone::Error, why);
        }
        None => {}
    }

    if !doc.pins.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for pin in doc.pins.list() {
                pin_chip(ui, chat, pin, theme);
            }
        });
    }

    if let Some(error) = showing_error(doc, failure) {
        let line = ui.add(
            egui::Label::new(
                egui::RichText::new("The compile error on screen goes with this message.")
                    .font(theme::description_font())
                    .color(theme::rgb(theme.warning)),
            )
            .wrap(),
        );
        line.on_hover_text(error);
    }

    // The field, with Send or Stop at the foot of its right edge.
    let whole = ui.available_width();
    let row = ui.text_style_height(&egui::TextStyle::Body);
    let tallest = row * BOX_ROWS.1 + SPACE_SM;
    let start = ui.cursor().min;
    let field_width = (whole - SEND_ROOM - SPACE_XS).max(0.0);
    let room = egui::Rect::from_min_size(start, egui::vec2(field_width, tallest));
    let used = ui
        .scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("assistant-box-scroll")
                .max_height(tallest)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let field = egui::TextEdit::multiline(&mut chat.draft)
                        .id(id)
                        .desired_rows(BOX_ROWS.0)
                        .desired_width(f32::INFINITY)
                        .return_key(egui::KeyboardShortcut::new(
                            egui::Modifiers::SHIFT,
                            Key::Enter,
                        ))
                        .hint_text("Ask about this scene (Shift+Enter: new line)")
                        .show(ui);
                    widgets::name_control(ui, field.response.id, BOX_NAME);
                });
        })
        .response
        .rect;

    // Level with a two-line field, and at the foot of a taller one.
    let beside = egui::Rect::from_min_max(
        egui::pos2(
            room.right() + SPACE_XS,
            used.bottom() - used.height().min(SEND_HEIGHT),
        ),
        egui::pos2(start.x + whole, used.bottom()),
    );
    let busy = chat.is_busy();
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(beside).layout(layout),
        |ui| {
            if busy {
                let stopping = chat.assistant.is_cancelling();
                ui.add_enabled_ui(!stopping, |ui| {
                    let label = if stopping { "Stopping" } else { "Stop" };
                    if widgets::button(ui, theme, None, label)
                        .on_hover_text("Stop the answer")
                        .clicked()
                    {
                        asked.stop = true;
                    }
                });
            } else {
                ui.add_enabled_ui(!chat.draft.trim().is_empty(), |ui| {
                    if widgets::primary_button(ui, theme, "Send")
                        .on_hover_text("Send the message with its pins (Enter)")
                        .clicked()
                    {
                        asked.send = true;
                    }
                });
            }
        },
    );
}

/// A pin of the message being written: a chip that is on while the pin goes
/// with it.
fn pin_chip(ui: &mut Ui, chat: &mut ChatUi, pin: &Pin, theme: &Palette) {
    let mut sent = !chat.left_out.contains(&pin.id);
    let was = sent;
    let (state, tip) = if was {
        (
            "sent with this message",
            "Sent with this message. Click to leave it out.",
        )
    } else {
        (
            "left out of this message",
            "Left out of this message. Click to send it.",
        )
    };
    let mut chip = egui_material3::MaterialChip::filter(pin.label.clone(), &mut sent).small();
    if !was {
        chip = chip.content_color(theme::rgb(theme.text_faint));
    }
    let chip = chip.show(ui);
    widgets::name_control(ui, chip.response.id, format_args!("{}, {state}", pin.label));
    let clicked = chip.clicked();
    super::help::tooltip(widgets::in_view(chip.response), tip);
    if clicked {
        if was {
            chat.left_out.push(pin.id);
        } else {
            chat.left_out.retain(|id| *id != pin.id);
        }
    }
}

/// The waiting proposal's buttons and what they would do, kept over the
/// composer however long the diff is.
fn verdict(ui: &mut Ui, theme: &Palette, review: &Review, asked: &mut Asked) {
    let files = review.files.len();
    let refused = review.proposal.refused().len();
    let mut summary = String::new();
    if files > 0 {
        let s = if files == 1 { "" } else { "s" };
        summary = format!("{files} file{s}");
    }
    if refused > 0 {
        if !summary.is_empty() {
            summary.push_str(", ");
        }
        let s = if refused == 1 { "" } else { "s" };
        summary.push_str(&format!("{refused} block{s} not applied"));
    }
    aside(ui, theme, summary);
    ui.horizontal(|ui| {
        if files == 0 {
            if widgets::button(ui, theme, None, "Dismiss").clicked() {
                asked.discard = true;
            }
            return;
        }
        if widgets::primary_button(ui, theme, "Accept changes")
            .on_hover_text("Put the changes in the Editor's tabs, unsaved")
            .clicked()
        {
            asked.accept = true;
        }
        if widgets::button(ui, theme, None, "Discard")
            .on_hover_text("Leave the code as it is")
            .clicked()
        {
            asked.discard = true;
        }
    });
}

/// What went wrong, wrapped, as tall as its words: a banner's buttons row
/// takes all the height it is offered, which here is the conversation's.
fn trouble(ui: &mut Ui, theme: &Palette, tone: Tone, why: &str) {
    let colour = tone.colour(theme);
    ui.horizontal_top(|ui| {
        super::icon::show(ui, tone.icon(), super::icon::INLINE, theme::rgb(colour));
        ui.add(egui::Label::new(egui::RichText::new(why).color(theme::rgb(theme.text))).wrap());
    });
}

/// A reply's or a request's words, wrapped, with its code in monospace.
fn said(ui: &mut Ui, theme: &Palette, text: &str) {
    pieces(text, |code, piece| {
        let words = egui::RichText::new(piece).color(theme::rgb(theme.text));
        if !code {
            ui.add(egui::Label::new(words).wrap());
            return;
        }
        egui::Frame::new()
            .fill(theme::rgb(theme.raised))
            .corner_radius(SPACE_XS)
            .inner_margin(SPACE_XS)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(words.monospace()).wrap());
            });
    });
}

/// Splits `text` into words and code: what stands between ``` fences, and an
/// edit block with its markers, as it arrives. The fences are not handed on.
fn pieces<'a>(text: &'a str, mut each: impl FnMut(bool, &'a str)) {
    let mut give = |code: bool, from: usize, to: usize| {
        let piece = text
            .get(from..to)
            .map(|piece| piece.trim_matches(['\r', '\n']));
        if let Some(piece) = piece.filter(|piece| !piece.trim().is_empty()) {
            each(code, piece);
        }
    };
    let (mut start, mut at) = (0, 0);
    let (mut fenced, mut block) = (false, false);
    for line in text.split_inclusive('\n') {
        let end = at + line.len();
        if !block && line.trim_start().starts_with("```") {
            give(fenced, start, at);
            fenced = !fenced;
            start = end;
        } else if !block && line.trim_end() == SEARCH {
            if !fenced {
                give(false, start, at);
                start = at;
            }
            block = true;
        } else if block && line.trim_end() == REPLACE {
            block = false;
            if !fenced {
                give(true, start, end);
                start = end;
            }
        }
        at = end;
    }
    give(fenced || block, start, at);
}

/// A quieter line: who, or what is happening.
fn aside(ui: &mut Ui, theme: &Palette, text: impl Into<String>) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .font(theme::description_font())
                .color(theme::rgb(theme.text_muted)),
        )
        .wrap(),
    );
}

/// The pinned places of a sent message, as their chips read.
fn places(excerpts: &[Excerpt]) -> String {
    let mut out = String::from("With ");
    for (index, excerpt) in excerpts.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        let Excerpt {
            file,
            first_line,
            last_line,
            ..
        } = excerpt;
        out.push_str(file);
        out.push(' ');
        out.push_str(&first_line.to_string());
        if last_line != first_line {
            out.push('-');
            out.push_str(&last_line.to_string());
        }
    }
    out
}

fn conversation(ui: &mut Ui, chat: &ChatUi, pinned: bool, theme: &Palette) {
    if let Some(notice) = chat.notice {
        aside(ui, theme, notice);
        ui.add_space(SPACE_SM);
    }
    let exchanges = chat.assistant.conversation().exchanges();
    if exchanges.is_empty() && chat.connecting.is_none() {
        let hint = if pinned {
            "Ask about the pinned code, or ask for a change."
        } else {
            "Select code and press Ctrl+Shift+P to pin it, then ask about it or ask for a change."
        };
        aside(
            ui,
            theme,
            format!("{hint} Changes are only made when you accept them."),
        );
    }
    for (index, exchange) in exchanges.iter().enumerate() {
        request(ui, theme, &exchange.request);
        reply(ui, theme, &exchange.reply);
        if let Some(review) = &chat.review
            && review.exchange == index
        {
            proposal(ui, theme, review);
        }
        for (_, outcome) in chat.outcomes.iter().filter(|(at, _)| *at == index) {
            ui.add_space(SPACE_XS);
            aside(ui, theme, outcome.as_str());
        }
        ui.add_space(SPACE_SM);
        widgets::section_rule(ui, theme);
        ui.add_space(SPACE_SM);
    }
    if let Some(connecting) = &chat.connecting {
        request(ui, theme, &connecting.request);
        aside(ui, theme, "Connecting\u{2026}");
    }
}

fn request(ui: &mut Ui, theme: &Palette, request: &Request) {
    aside(ui, theme, "You");
    said(ui, theme, &request.text);
    if !request.excerpts.is_empty() {
        aside(ui, theme, places(&request.excerpts));
    }
    ui.add_space(SPACE_XS);
}

fn reply(ui: &mut Ui, theme: &Palette, reply: &Reply) {
    aside(ui, theme, "Assistant");
    match reply {
        Reply::Streaming { text, heard, retry } => {
            if !text.is_empty() {
                said(ui, theme, text);
            }
            if let Some(retry) = retry {
                aside(
                    ui,
                    theme,
                    format!(
                        "{}: {}. Trying again in {} s ({} of {}).",
                        retry.who,
                        retry.why,
                        retry.wait.as_secs().max(1),
                        retry.retry,
                        retry.of
                    ),
                );
            } else if text.is_empty() {
                aside(
                    ui,
                    theme,
                    if *heard {
                        "Thinking\u{2026}"
                    } else {
                        "Waiting for the model\u{2026}"
                    },
                );
            }
        }
        Reply::Done { parsed, .. } => {
            let prose = parsed.prose.trim();
            if !prose.is_empty() {
                said(ui, theme, prose);
            }
        }
        Reply::Failed { text, error } => {
            if !text.is_empty() {
                said(ui, theme, text);
            }
            trouble(ui, theme, Tone::Error, &llm_settings::plain_words(error));
        }
        Reply::Cancelled { text } => {
            if !text.is_empty() {
                said(ui, theme, text);
            }
            aside(ui, theme, "Stopped.");
        }
    }
}

fn proposal(ui: &mut Ui, theme: &Palette, review: &Review) {
    ui.add_space(SPACE_XS);
    for file in &review.files {
        ui.label(
            egui::RichText::new(format!("Changes to {}", file.file))
                .strong()
                .color(theme::rgb(theme.text)),
        );
        egui::ScrollArea::horizontal()
            .id_salt(("assistant-diff", review.exchange, file.file.as_str()))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for line in &file.lines {
                    diff_line(ui, theme, line);
                }
            });
        ui.add_space(SPACE_SM);
    }
    let refused = review.proposal.refused();
    if !refused.is_empty() {
        aside(ui, theme, "Not applied:");
        for block in refused {
            let file = block.file.as_deref().unwrap_or("no file");
            said(
                ui,
                theme,
                &format!("Block {} ({file}): {}.", block.block, block.why),
            );
        }
        ui.add_space(SPACE_XS);
    }
}

/// One line of a diff: a sign and the line's number, so that added and
/// removed do not rest on colour, and a tint.
fn diff_line(ui: &mut Ui, theme: &Palette, line: &diff::Line) {
    let (sign, tint) = match line.kind {
        Kind::Added => ('+', Some(theme.success)),
        Kind::Removed => ('-', Some(theme.danger)),
        Kind::Same => (' ', None),
        Kind::Gap => {
            ui.label(
                egui::RichText::new("  \u{2026}")
                    .monospace()
                    .color(theme::rgb(theme.text_faint)),
            );
            return;
        }
    };
    let mut text = egui::RichText::new(format!("{sign} {:>4}  {}", line.number, line.text))
        .monospace()
        .color(theme::rgb(theme.text));
    if let Some(tint) = tint {
        let tint = theme::rgb(tint);
        text = text.background_color(egui::Color32::from_rgba_unmultiplied(
            tint.r(),
            tint.g(),
            tint.b(),
            DIFF_TINT,
        ));
    }
    ui.add(egui::Label::new(text).extend());
}

#[cfg(test)]
mod tests {
    use super::pieces;

    #[test]
    fn code_is_told_from_words() {
        let split = |text| {
            let mut out = Vec::new();
            pieces(text, |code, piece| out.push((code, piece)));
            out
        };
        assert_eq!(
            split("Like this:\n```glsl\nfloat a;\n```\nDone."),
            [(false, "Like this:"), (true, "float a;"), (false, "Done.")],
            "a fence is code, its ticks left out"
        );
        assert_eq!(
            split("FILE: a\n<<<<<<< SEARCH\nx\n=======\ny"),
            [(false, "FILE: a"), (true, "<<<<<<< SEARCH\nx\n=======\ny")],
            "a block still arriving is code"
        );
        assert_eq!(split("Plain."), [(false, "Plain.")], "words alone");
    }
}

// ============================================================================
// Module:       strobe_app::ui::ai
// Description:  Settings > AI: the provider, model, address, token budget and
//               API key, "List models" and "Test connection".
//
// Dependencies: egui; super::{form, widgets, theme}, crate::llm_settings,
//               crate::prefs, strobe-llm
// ============================================================================

//! The AI page of Settings (D1354).
//!
//! The choices are preferences and are edited in place ([`LlmUi::pref`]), so
//! the usual debounced save writes them. The key field is a draft that goes
//! to the credential store on Save and is then forgotten; the page never
//! reads a saved key back.
//!
//! Every store call and every request runs on its own thread and answers
//! over a channel, looked at once per frame while the page is drawn. A
//! change of provider, model or address drops the answer to a request still
//! out, and cancels it.

use super::form::{self, Row};
use super::theme::SPACE_SM;
use super::widgets;
use crate::icon::Icon;
use crate::llm_settings::{self, KeyStore, MemoryKeys, provider_from_key, provider_key};
use crate::palette::Palette;
use crate::prefs::LlmPref;
use egui::Ui;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;
use strobe_llm::{CancelToken, Provider};

/// The provider row, also in Settings' search index.
pub const PROVIDER: &str = "AI provider";
/// The model row.
pub const MODEL: &str = "Model";
/// The token budget row.
pub const BUDGET: &str = "Answer token budget";
/// The API key row.
pub const KEY: &str = "API key";
/// The connection test row.
pub const TEST: &str = "Connection";
/// The address row, drawn for Ollama and a custom server only.
const ADDRESS: &str = "Server address";

/// How often the control window wakes while an answer is awaited.
const POLL: Duration = Duration::from_millis(100);
/// The widest a text field or dropdown in this page grows.
const FIELD: f32 = 220.0;
/// The token budget's field.
const NUMBER: f32 = 120.0;
/// How tall the list of models grows before it scrolls.
const LIST_HEIGHT: f32 = 220.0;

/// What is known about the chosen provider's key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum KeyState {
    /// The store has not been asked yet.
    #[default]
    Unknown,
    /// A thread is asking it.
    Busy,
    /// A key is saved.
    Saved,
    /// None is saved.
    None,
    /// The store could not be used; why.
    Unavailable(String),
}

/// What a request on the network was for.
enum Answer {
    Models(Result<Vec<String>, String>),
    Tested(Result<(), String>),
}

/// The request that is out.
struct Request {
    answer: Receiver<Answer>,
    cancel: CancelToken,
}

/// The last thing to tell the person.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Report {
    good: bool,
    text: String,
}

/// The AI page's state.
pub struct LlmUi {
    /// The saved choices.
    pub pref: LlmPref,
    keys: Arc<dyn KeyStore>,
    /// The key being typed. Cleared when it is saved or the provider changes.
    key_draft: String,
    /// The budget as typed; digits only.
    budget_draft: String,
    key: KeyState,
    key_answer: Option<Receiver<KeyState>>,
    request: Option<Request>,
    models: Vec<String>,
    report: Option<Report>,
}

impl std::fmt::Debug for LlmUi {
    /// Without the key being typed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LlmUi")
            .field("pref", &self.pref)
            .finish_non_exhaustive()
    }
}

impl Drop for LlmUi {
    fn drop(&mut self) {
        self.stop();
    }
}

impl LlmUi {
    /// The page for the saved choices, with keys kept in memory until
    /// [`Self::use_store`] gives it the real store.
    #[must_use]
    pub fn new(pref: LlmPref) -> Self {
        let budget_draft = pref
            .max_tokens
            .map(|budget| budget.to_string())
            .unwrap_or_default();
        Self {
            pref,
            keys: Arc::new(MemoryKeys::default()),
            key_draft: String::new(),
            budget_draft,
            key: KeyState::Unknown,
            key_answer: None,
            request: None,
            models: Vec::new(),
            report: None,
        }
    }

    /// Whether the store was never asked and no thread was started: nothing
    /// is waiting to be looked for.
    #[cfg(test)]
    pub(super) fn untouched(&self) -> bool {
        self.key == KeyState::Unknown && self.key_answer.is_none() && self.request.is_none()
    }

    /// Keeps keys in `keys` from now on.
    pub fn use_store(&mut self, keys: Arc<dyn KeyStore>) {
        self.keys = keys;
        self.key = KeyState::Unknown;
        self.key_answer = None;
    }

    /// The store, for whoever makes a request with these settings
    /// ([`llm_settings::config`], off the UI thread).
    #[must_use]
    pub fn store(&self) -> Arc<dyn KeyStore> {
        Arc::clone(&self.keys)
    }

    /// Cancels the request that is out, if one is, and forgets its answer.
    fn stop(&mut self) {
        if let Some(request) = self.request.take() {
            request.cancel.cancel();
        }
    }

    /// What was learned no longer applies: the address or model changed.
    fn forget_answers(&mut self) {
        self.stop();
        self.report = None;
        self.models.clear();
    }

    /// Changes the provider: its own default model and address, and its own
    /// key.
    fn choose(&mut self, provider: Provider) {
        if provider_key(provider) == self.pref.provider {
            return;
        }
        self.forget_answers();
        self.pref.provider = provider_key(provider).to_owned();
        self.pref.model = provider.default_model().unwrap_or_default().to_owned();
        self.pref.base_url.clear();
        self.key_draft.clear();
        self.key = KeyState::Unknown;
        self.key_answer = None;
    }

    /// Runs `work` on the store off the UI thread; its answer is what is
    /// known of the key afterwards.
    fn ask_store(
        &mut self,
        work: impl FnOnce(&dyn KeyStore, Provider) -> KeyState + Send + 'static,
    ) {
        let keys = self.store();
        let provider = provider_from_key(&self.pref.provider);
        let (send, answer) = channel();
        let spawned = std::thread::Builder::new()
            .name("llm-keys".to_owned())
            .spawn(move || {
                // Nobody waits any more once the provider has changed.
                drop(send.send(work(keys.as_ref(), provider)));
            });
        match spawned {
            Ok(_) => {
                self.key = KeyState::Busy;
                self.key_answer = Some(answer);
            }
            Err(error) => self.key = KeyState::Unavailable(error.to_string()),
        }
    }

    /// Asks whether a key is saved.
    fn check_key(&mut self) {
        self.ask_store(|keys, provider| match keys.load(provider) {
            Ok(Some(_)) => KeyState::Saved,
            Ok(None) => KeyState::None,
            Err(error) => KeyState::Unavailable(error.to_string()),
        });
    }

    /// Saves the typed key and forgets the typing.
    fn save_key(&mut self) {
        let typed = std::mem::take(&mut self.key_draft);
        if typed.trim().is_empty() {
            return;
        }
        self.forget_answers();
        self.ask_store(move |keys, provider| match keys.save(provider, &typed) {
            Ok(()) => KeyState::Saved,
            Err(error) => KeyState::Unavailable(error.to_string()),
        });
    }

    /// Removes the saved key.
    fn remove_key(&mut self) {
        self.forget_answers();
        self.ask_store(|keys, provider| match keys.remove(provider) {
            Ok(()) => KeyState::None,
            Err(error) => KeyState::Unavailable(error.to_string()),
        });
    }

    /// Runs `work` as the one request out, with the settings as they are now.
    fn ask_provider(
        &mut self,
        work: impl FnOnce(&LlmPref, &dyn KeyStore, &CancelToken) -> Answer + Send + 'static,
    ) {
        self.stop();
        self.report = None;
        let keys = self.store();
        let pref = self.pref.clone();
        let cancel = CancelToken::new();
        let stop = cancel.clone();
        let (send, answer) = channel();
        let spawned = std::thread::Builder::new()
            .name("llm-request".to_owned())
            .spawn(move || {
                drop(send.send(work(&pref, keys.as_ref(), &stop)));
            });
        match spawned {
            Ok(_) => self.request = Some(Request { answer, cancel }),
            Err(error) => {
                self.report = Some(Report {
                    good: false,
                    text: format!("Could not start the request: {error}"),
                });
            }
        }
    }

    /// Asks the provider which models it offers.
    fn list_models(&mut self) {
        self.models.clear();
        self.ask_provider(|pref, keys, cancel| {
            let listed = llm_settings::endpoint(pref, keys)
                .map_err(|missing| missing.to_string())
                .and_then(|to| {
                    strobe_llm::list_models(
                        to.provider,
                        to.key.as_ref(),
                        to.base_url.as_deref(),
                        cancel,
                    )
                    .map_err(|error| llm_settings::plain_words(&error))
                });
            Answer::Models(listed)
        });
    }

    /// Sends one short message with the settings as they are.
    fn test(&mut self) {
        self.ask_provider(|pref, keys, cancel| {
            let tested = llm_settings::config(pref, keys)
                .map_err(|missing| missing.to_string())
                .and_then(|config| {
                    llm_settings::test_connection(config, cancel)
                        .map_err(|error| llm_settings::plain_words(&error))
                });
            Answer::Tested(tested)
        });
    }

    /// Takes in whatever the threads have answered.
    fn poll(&mut self) {
        if let Some(answer) = &self.key_answer {
            match answer.try_recv() {
                Ok(state) => {
                    self.key = state;
                    self.key_answer = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.key = KeyState::Unavailable("it stopped answering".to_owned());
                    self.key_answer = None;
                }
            }
        }
        let Some(request) = &self.request else {
            return;
        };
        let answer = match request.answer.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Answer::Tested(Err("The request stopped without an answer.".to_owned()))
            }
        };
        self.request = None;
        self.report = Some(match answer {
            Answer::Models(Ok(models)) => {
                let text = match models.len() {
                    0 => "Connected, but it offers no models.".to_owned(),
                    1 => "1 model. Click it to use it.".to_owned(),
                    n => format!("{n} models. Click one to use it."),
                };
                self.models = models;
                Report { good: true, text }
            }
            Answer::Tested(Ok(())) => Report {
                good: true,
                text: "Connected: the model answered.".to_owned(),
            },
            Answer::Models(Err(text)) | Answer::Tested(Err(text)) => Report { good: false, text },
        });
    }
}

/// Draws the page.
pub fn show(ui: &mut Ui, theme: &Palette, state: &mut LlmUi) {
    if state.key == KeyState::Unknown {
        state.check_key();
    }
    state.poll();
    if state.key_answer.is_some() || state.request.is_some() {
        ui.ctx().request_repaint_after(POLL);
    }
    let provider = provider_from_key(&state.pref.provider);
    form::group(ui, theme, "Provider", |group| {
        provider_row(group, state, provider);
        if llm_settings::takes_address(provider) {
            address_row(group, theme, state, provider);
        }
        key_row(group, theme, state, provider);
    });
    form::group(ui, theme, "Answers", |group| {
        model_row(group, theme, state);
        if !state.models.is_empty() {
            model_list(group, state);
        }
        budget_row(group, theme, state);
        test_row(group, theme, state);
    });
}

/// How a provider reads in the dropdown.
const fn choice_label(provider: Provider) -> &'static str {
    match provider {
        Provider::Custom => "Custom server",
        Provider::Anthropic
        | Provider::OpenAi
        | Provider::Google
        | Provider::OpenRouter
        | Provider::Ollama => provider.label(),
    }
}

fn provider_row(group: &mut form::Group<'_>, state: &mut LlmUi, provider: Provider) {
    let row = Row::new(PROVIDER).description(
        "Who answers. Custom server is any server that speaks OpenAI's Chat Completions.",
    );
    group.row(row, |ui| {
        let options =
            Provider::ALL.map(|provider| (provider_key(provider), choice_label(provider)));
        let mut chosen = provider_key(provider);
        let width = ui.available_width().min(FIELD);
        if widgets::select(ui, "llm-provider", PROVIDER, &mut chosen, &options, width).changed() {
            state.choose(provider_from_key(chosen));
        }
    });
}

fn address_row(
    group: &mut form::Group<'_>,
    theme: &Palette,
    state: &mut LlmUi,
    provider: Provider,
) {
    let (words, hint) = match provider.default_base_url() {
        Some(default) => (
            "Where the server listens. Empty is Ollama on this computer.",
            default,
        ),
        None => (
            "Where the server listens. With a key, another computer must be reached over https.",
            "https://host/v1",
        ),
    };
    group.row(Row::new(ADDRESS).description(words), |ui| {
        let width = ui.available_width().min(FIELD);
        if form::field(ui, theme, ADDRESS, &mut state.pref.base_url, hint, width).changed() {
            state.forget_answers();
        }
    });
}

fn key_row(group: &mut form::Group<'_>, theme: &Palette, state: &mut LlmUi, provider: Provider) {
    let words = if provider.needs_key() {
        "Your own key, kept in this computer's credential store, never in Strobe's files."
    } else {
        "Only if your server asks for one. Kept in this computer's credential store."
    };
    let mut row = Row::new(KEY).description(words);
    let why;
    match &state.key {
        KeyState::Saved => row = row.status(Icon::Check, "Saved", theme.success),
        KeyState::None if provider.needs_key() => {
            row = row.status(Icon::Info, "Not saved", theme.text_muted);
        }
        KeyState::Unavailable(error) => {
            why = format!("No key is saved: {error}.");
            row = row.note(&why, theme.warning);
        }
        KeyState::None | KeyState::Unknown | KeyState::Busy => {}
    }
    let idle = state.key_answer.is_none();
    let saved = state.key == KeyState::Saved;
    group.wide_row(row, |ui| {
        if saved
            && ui
                .add_enabled_ui(idle, |ui| widgets::button(ui, theme, None, "Remove"))
                .inner
                .clicked()
        {
            state.remove_key();
        }
        let ready = idle && !state.key_draft.trim().is_empty();
        let save = ui
            .add_enabled_ui(ready, |ui| widgets::button(ui, theme, None, "Save"))
            .inner
            .clicked();
        let width = ui.available_width().min(FIELD);
        let hint = if saved {
            "Replace the key"
        } else {
            "Paste the key"
        };
        let field = ui.add(
            egui_material3::MaterialInput::outlined(&mut state.key_draft)
                .password(true)
                .placeholder(hint)
                .width(width),
        );
        widgets::name_control(ui, field.id, KEY);
        let entered = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if save || (entered && idle) {
            state.save_key();
        }
    });
}

fn model_row(group: &mut form::Group<'_>, theme: &Palette, state: &mut LlmUi) {
    let row = Row::new(MODEL)
        .description("The model's id, as the provider names it. List models to pick one.");
    let busy = state.request.is_some();
    group.wide_row(row, |ui| {
        if ui
            .add_enabled_ui(!busy, |ui| widgets::button(ui, theme, None, "List models"))
            .inner
            .clicked()
        {
            state.list_models();
        }
        let width = ui.available_width().min(FIELD);
        if form::field(ui, theme, MODEL, &mut state.pref.model, "model id", width).changed() {
            state.stop();
            state.report = None;
        }
    });
}

/// The models the provider listed; a click takes one.
fn model_list(group: &mut form::Group<'_>, state: &mut LlmUi) {
    let mut chosen = None;
    group.block(|ui| {
        let height = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical()
            .id_salt("llm-models")
            .max_height(LIST_HEIGHT)
            .show_rows(ui, height, state.models.len(), |ui, shown| {
                for model in state.models.iter().take(shown.end).skip(shown.start) {
                    if ui
                        .selectable_label(*model == state.pref.model, model)
                        .clicked()
                    {
                        chosen = Some(model.clone());
                    }
                }
            });
        ui.add_space(SPACE_SM);
    });
    if let Some(model) = chosen {
        state.pref.model = model;
        state.models.clear();
        state.report = None;
    }
}

fn budget_row(group: &mut form::Group<'_>, theme: &Palette, state: &mut LlmUi) {
    let row = Row::new(BUDGET).description(
        "The most tokens one answer may take, thinking included where it counts. Empty leaves \
         it to the provider's client.",
    );
    group.row(row, |ui| {
        let width = ui.available_width().min(NUMBER);
        let draft = &mut state.budget_draft;
        if form::field(ui, theme, BUDGET, draft, "default", width).changed() {
            draft.retain(|c| c.is_ascii_digit());
            // Nine digits always fit; no model answers in a billion tokens.
            draft.truncate(9);
            state.pref.max_tokens = draft.parse().ok().filter(|budget| *budget > 0);
            state.stop();
            state.report = None;
        }
    });
}

fn test_row(group: &mut form::Group<'_>, theme: &Palette, state: &mut LlmUi) {
    let busy = state.request.is_some();
    let mut row = Row::new(TEST).description(
        "Sends one short message to the model. A paid provider bills it as a very small request.",
    );
    if busy {
        row = row.status(Icon::Refresh, "Asking", theme.text_muted);
    }
    if let Some(report) = &state.report {
        row = row.note(
            &report.text,
            if report.good {
                theme.success
            } else {
                theme.warning
            },
        );
    }
    let mut cancel = false;
    let mut test = false;
    group.row(row, |ui| {
        if busy {
            cancel = widgets::button(ui, theme, None, "Cancel").clicked();
        } else {
            test = widgets::button(ui, theme, None, "Test connection").clicked();
        }
    });
    if cancel {
        state.stop();
        state.report = Some(Report {
            good: false,
            text: "Cancelled. The provider may still have billed the request.".to_owned(),
        });
    }
    if test {
        state.test();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context as _, Result, bail, ensure};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    /// Polls until nothing is awaited.
    fn settle(state: &mut LlmUi) -> Result<()> {
        let started = Instant::now();
        while state.key_answer.is_some() || state.request.is_some() {
            if started.elapsed() > Duration::from_secs(20) {
                bail!("no answer");
            }
            std::thread::sleep(Duration::from_millis(5));
            state.poll();
        }
        Ok(())
    }

    #[test]
    fn saving_and_removing_a_key_updates_what_is_shown() -> Result<()> {
        let mut state = LlmUi::new(LlmPref::default());
        state.check_key();
        settle(&mut state)?;
        ensure!(state.key == KeyState::None, "{:?}", state.key);
        state.key_draft = "test-value".to_owned();
        state.save_key();
        ensure!(state.key_draft.is_empty(), "the typing is forgotten");
        settle(&mut state)?;
        ensure!(state.key == KeyState::Saved, "{:?}", state.key);
        state.remove_key();
        settle(&mut state)?;
        ensure!(state.key == KeyState::None, "{:?}", state.key);
        Ok(())
    }

    #[test]
    fn a_machine_with_no_store_says_so() -> Result<()> {
        let mut state = LlmUi::new(LlmPref::default());
        state.use_store(Arc::new(MemoryKeys::unavailable()));
        state.check_key();
        settle(&mut state)?;
        ensure!(
            matches!(state.key, KeyState::Unavailable(_)),
            "{:?}",
            state.key
        );
        state.test();
        settle(&mut state)?;
        let report = state.report.as_ref().context("a report")?;
        ensure!(
            !report.good && report.text.contains("credential store"),
            "{report:?}"
        );
        Ok(())
    }

    #[test]
    fn another_provider_brings_its_own_model_and_no_address() {
        let mut state = LlmUi::new(LlmPref::default());
        state.pref.base_url = "http://localhost:1".to_owned();
        state.key_draft = "half typed".to_owned();
        state.choose(Provider::Ollama);
        assert_eq!(state.pref.provider, "ollama", "chosen");
        assert!(state.pref.model.is_empty(), "no default model");
        assert!(state.pref.base_url.is_empty(), "no address carried over");
        assert!(state.key_draft.is_empty(), "nor the typed key");
    }

    #[test]
    fn listed_models_arrive_from_the_server() -> Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        std::thread::spawn(move || {
            let Ok((mut socket, _)) = listener.accept() else {
                return;
            };
            let mut buf = [0u8; 4096];
            if socket.read(&mut buf).is_err() {
                return;
            }
            let body = r#"{"data":[{"id":"small"},{"id":"large"}]}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            drop(socket.write_all(reply.as_bytes()));
            while matches!(socket.read(&mut buf), Ok(n) if n > 0) {}
        });
        let mut state = LlmUi::new(LlmPref::default());
        state.choose(Provider::Custom);
        state.pref.base_url = format!("http://{address}/v1");
        state.list_models();
        settle(&mut state)?;
        ensure!(state.models == ["small", "large"], "{:?}", state.report);
        Ok(())
    }

    #[test]
    fn the_state_prints_no_key() {
        let mut state = LlmUi::new(LlmPref::default());
        state.key_draft = "do-not-print".to_owned();
        assert!(
            !format!("{state:?}").contains("do-not-print"),
            "Debug hides the draft"
        );
    }
}

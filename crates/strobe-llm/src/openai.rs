// ============================================================================
// Module:       strobe_llm::openai
// Description:  OpenAI's Chat Completions API as an `Author`, and the
//               servers that speak it: OpenRouter, Ollama and custom ones.
//
// Dependencies: serde_json; crate::{author, cancel, error, http, key,
//               provider, stream}
// ============================================================================

//! GPT through `POST /v1/chat/completions` (D600), and the same request to
//! any compatible server (D1286).
//!
//! - **Key**: the caller's, sent only as the `Authorization` header, never
//!   logged, never written, never in an error (BYOK). Ollama and a custom
//!   server may have none, and then no header is sent.
//! - **Request**: the model, the system prompt as the `system` message, every
//!   turn so far, and a token budget. A picture is an `image_url` part
//!   holding a `data:` URL, so nothing is uploaded or hosted.
//! - **Fields each server takes** ([`Flavour`]): OpenAI and OpenRouter the
//!   budget as `max_completion_tokens`, Ollama and custom servers as
//!   `max_tokens`, which every version of them reads. OpenAI and Ollama are
//!   asked for usage with `stream_options`; OpenRouter always sends it and
//!   ignores the field, and a custom server is not sent a field it may
//!   refuse, so its usage may read zero.
//! - **History is append-only**: the reply's text is replayed as the
//!   assistant's turn.
//! - **Reply**: streamed (`"stream": true`, D864): the `delta.content` pieces
//!   of `choices[0]` joined until `[DONE]`. A `delta.refusal`, a
//!   `content_filter` stop, a `length` stop, an `error` chunk or a stream
//!   that ends with neither `[DONE]` nor a `finish_reason` is an error
//!   naming it.
//!
//! **Not run against the real API** (backlog I-07, I-17): the shapes follow
//! each service's documentation and are tested with canned and loopback
//! streams only.

use crate::author::{Author, Part, Update, Usage};
use crate::cancel::CancelToken;
use crate::error::Error;
use crate::http;
use crate::key::ApiKey;
use crate::provider::{self, Provider};
use crate::stream::{self, Event, Flow, Sink};
use serde_json::{Value, json};
use std::sync::mpsc::Receiver;

/// The endpoint, after the base URL.
const PATH: &str = "/chat/completions";
/// Room for reasoning and a whole scene.
const MAX_TOKENS: u32 = 32_000;

/// What differs between the servers that speak Chat Completions.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Flavour {
    /// Who answers, for messages.
    who: &'static str,
    /// The name of the answer's token budget.
    budget: &'static str,
    /// The budget itself.
    max_tokens: u32,
    /// Whether usage is asked for with `stream_options`.
    usage_option: bool,
}

/// OpenAI itself: newer models take only `max_completion_tokens`.
const OPENAI: Flavour = Flavour {
    who: "OpenAI",
    budget: "max_completion_tokens",
    max_tokens: MAX_TOKENS,
    usage_option: true,
};

/// How `provider` is spoken to. Anthropic and Google have their own clients,
/// so they are the strictest choice here should one reach it.
const fn flavour(provider: Provider) -> Flavour {
    match provider {
        Provider::OpenAi => OPENAI,
        Provider::OpenRouter => Flavour {
            who: "OpenRouter",
            budget: "max_completion_tokens",
            max_tokens: MAX_TOKENS,
            usage_option: false,
        },
        Provider::Ollama => Flavour {
            who: "Ollama",
            budget: "max_tokens",
            max_tokens: MAX_TOKENS,
            usage_option: true,
        },
        Provider::Custom | Provider::Anthropic | Provider::Google => Flavour {
            who: "custom server",
            budget: "max_tokens",
            max_tokens: MAX_TOKENS,
            usage_option: false,
        },
    }
}

/// A conversation with one model of an OpenAI-compatible server.
pub struct OpenAi {
    flavour: Flavour,
    key: Option<ApiKey>,
    model: String,
    url: String,
    messages: Vec<Value>,
    usage: Usage,
}

impl OpenAi {
    /// For `model` at `provider` (`OpenAi`, `OpenRouter`, `Ollama` or
    /// `Custom`), at `base_url` or the provider's own.
    pub fn new(
        provider: Provider,
        key: Option<ApiKey>,
        model: &str,
        base_url: Option<&str>,
    ) -> Result<Self, Error> {
        if matches!(provider, Provider::Anthropic | Provider::Google) {
            return Err(Error::Other(format!(
                "{} does not speak Chat Completions",
                provider.label()
            )));
        }
        if key.is_none() && provider.needs_key() {
            return Err(provider::no_key(provider));
        }
        let base = provider::base_url(provider, base_url, key.is_some())?;
        Ok(Self {
            flavour: flavour(provider),
            key,
            model: provider::model_name(model)?.to_owned(),
            url: format!("{base}{PATH}"),
            messages: Vec::new(),
            usage: Usage::default(),
        })
    }

    /// With room for `max_tokens` of answer, or the default for `None`.
    pub fn with_max_tokens(mut self, max_tokens: Option<u32>) -> Result<Self, Error> {
        if let Some(most) = provider::budget(max_tokens)? {
            self.flavour.max_tokens = most;
        }
        Ok(self)
    }
}

/// One turn's parts as Chat Completions content parts.
fn content(turn: &[Part]) -> Vec<Value> {
    turn.iter()
        .map(|part| match part {
            Part::Text(text) => json!({ "type": "text", "text": text }),
            Part::Image { media_type, base64 } => json!({
                "type": "image_url",
                "image_url": { "url": format!("data:{media_type};base64,{base64}") },
            }),
        })
        .collect()
}

/// The request body.
fn body(flavour: Flavour, model: &str, messages: &[Value]) -> Value {
    let mut body = json!({
        "model": model,
        "messages": messages,
        "stream": true,
    });
    if let Some(object) = body.as_object_mut() {
        object.insert(flavour.budget.to_owned(), json!(flavour.max_tokens));
        if flavour.usage_option {
            object.insert(
                "stream_options".to_owned(),
                json!({ "include_usage": true }),
            );
        }
    }
    body
}

/// Judges a whole answer, built by hand from a stream: the reply's text, or
/// an error saying why there is no usable answer.
fn read_answer(
    flavour: Flavour,
    text: &str,
    refusal: &str,
    finish: Option<&str>,
) -> Result<String, Error> {
    if !refusal.is_empty() {
        return Err(Error::Refused(format!(
            "the model declined (refusal): {}",
            http::bounded(refusal)
        )));
    }
    match finish {
        Some("length") => {
            return Err(Error::Truncated(format!(
                "the answer was cut off at {} ({})",
                flavour.budget, flavour.max_tokens
            )));
        }
        Some("content_filter") => {
            return Err(Error::Refused(format!(
                "the answer was withheld by {}'s content filter",
                flavour.who
            )));
        }
        Some("stop") | None => {}
        Some(other) => {
            return Err(Error::Other(format!(
                "the model stopped for a reason this client does not accept (finish_reason {other})"
            )));
        }
    }
    if text.trim().is_empty() {
        // Kept, the empty turn would be replayed as the assistant's answer.
        return Err(Error::Other(format!(
            "the model answered with no text (finish_reason {})",
            finish.unwrap_or("unstated")
        )));
    }
    Ok(text.to_owned())
}

/// A non-200 answer as one sentence.
fn http_error(status: u16, text: &str) -> Error {
    http::error_from_body(status, text, "/error/type", "/error/message")
}

/// An answer being assembled from `chat.completion.chunk` events.
struct Assembly {
    flavour: Flavour,
    text: String,
    refusal: String,
    finish: Option<String>,
    done: bool,
    chars: usize,
    /// Answer text the last event added.
    fresh: String,
    usage: Usage,
}

impl Assembly {
    fn new(flavour: Flavour) -> Self {
        Self {
            flavour,
            text: String::new(),
            refusal: String::new(),
            finish: None,
            done: false,
            chars: 0,
            fresh: String::new(),
            usage: Usage::default(),
        }
    }

    /// Takes one event: a chunk, an error, or the `[DONE]` sentinel.
    fn event(&mut self, event: &Event) -> Result<Flow, Error> {
        if event.data.trim() == "[DONE]" {
            self.done = true;
            return Ok(Flow::Done);
        }
        let value = stream::json_data(self.flavour.who, event)?;
        if value.get("error").is_some_and(|error| !error.is_null()) {
            return Err(stream::stream_error(
                self.flavour.who,
                &value,
                "/error/type",
                "/error/message",
            ));
        }
        // The last chunk carries only usage, with no choices.
        if let Some(usage) = value.get("usage").filter(|usage| !usage.is_null()) {
            let read = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
            self.usage = Usage {
                input: read("prompt_tokens"),
                output: read("completion_tokens"),
            };
        }
        let Some(choice) = value.pointer("/choices/0") else {
            return Ok(Flow::Continue);
        };
        if let Some(piece) = choice.pointer("/delta/content").and_then(Value::as_str) {
            self.chars += piece.chars().count();
            self.text.push_str(piece);
            self.fresh.push_str(piece);
        }
        if let Some(piece) = choice.pointer("/delta/refusal").and_then(Value::as_str) {
            self.refusal.push_str(piece);
        }
        if let Some(finish) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish = Some(finish.to_owned());
        }
        Ok(Flow::Continue)
    }

    /// The stream is over: the text, or why it is not usable.
    fn finish(self) -> Result<String, Error> {
        // `[DONE]` is the end marker; a server that closes right after the
        // chunk with a `finish_reason` has also said it was whole.
        if !self.done && self.finish.is_none() {
            return Err(Error::Truncated(format!(
                "the {} stream ended before its finish_reason, so the answer is cut short \
                 ({} chars of text had arrived)",
                self.flavour.who, self.chars
            )));
        }
        read_answer(
            self.flavour,
            &self.text,
            &self.refusal,
            self.finish.as_deref(),
        )
    }
}

/// Reads a whole stream: the reply's text.
fn read_stream(
    flavour: Flavour,
    rx: &Receiver<stream::Msg>,
    limits: stream::Limits,
    sink: &mut Sink<'_>,
) -> Result<String, Error> {
    let mut assembly = Assembly::new(flavour);
    let cancel = sink.cancel.clone();
    let ran = stream::run(rx, flavour.who, limits, &cancel, |event| {
        let flow = assembly.event(event)?;
        sink.event(&std::mem::take(&mut assembly.fresh), assembly.chars);
        Ok(flow)
    });
    sink.usage = assembly.usage;
    ran?;
    assembly.finish()
}

impl Author for OpenAi {
    fn describe(&self) -> String {
        format!("{} {}", self.flavour.who, self.model)
    }

    fn usage(&self) -> Usage {
        self.usage
    }

    fn start(&mut self, system: &str) {
        self.messages = vec![json!({ "role": "system", "content": system })];
    }

    fn send(
        &mut self,
        turn: Vec<Part>,
        cancel: &CancelToken,
        on_update: &mut dyn FnMut(Update<'_>),
    ) -> Result<String, Error> {
        self.messages
            .push(json!({ "role": "user", "content": content(&turn) }));
        let body = body(self.flavour, &self.model, &self.messages);
        let bearer = self
            .key
            .as_ref()
            .map(|key| format!("Bearer {}", key.expose()));
        let headers: Vec<(&str, &str)> = bearer
            .iter()
            .map(|bearer| ("authorization", bearer.as_str()))
            .collect();
        let request = stream::Request {
            url: &self.url,
            headers: &headers,
            body: &body,
            http_error,
        };
        let flavour = self.flavour;
        let mut sink = Sink::new(flavour.who, cancel, on_update);
        let outcome = stream::open(&request, &mut sink)
            .and_then(|rx| read_stream(flavour, &rx, stream::LIMITS, &mut sink));
        self.usage = self.usage.plus(sink.usage);
        match outcome {
            Ok(text) => {
                self.messages
                    .push(json!({ "role": "assistant", "content": text }));
                Ok(text)
            }
            Err(error) => {
                // The turn got no answer: take it back, so a retry does not
                // send two user turns in a row.
                self.messages.pop();
                Err(error.redacted(self.key.as_ref()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, ensure};

    #[test]
    fn the_picture_is_a_data_url_and_the_system_prompt_leads() -> Result<()> {
        let turn = vec![
            Part::Image {
                media_type: "image/jpeg".to_owned(),
                base64: "AAAA".to_owned(),
            },
            Part::Text("Make a scene.".to_owned()),
        ];
        let messages = vec![
            json!({ "role": "system", "content": "the skill" }),
            json!({ "role": "user", "content": content(&turn) }),
        ];
        let body = body(OPENAI, "gpt-5", &messages);
        ensure!(
            body["messages"][0]["role"] == "system",
            "system first: {body}"
        );
        ensure!(
            body["messages"][1]["content"][0]["image_url"]["url"] == "data:image/jpeg;base64,AAAA",
            "the image as a data URL: {body}"
        );
        ensure!(
            body["max_completion_tokens"] == MAX_TOKENS,
            "the token budget: {body}"
        );
        Ok(())
    }

    #[test]
    fn each_server_is_sent_only_the_fields_it_takes() -> Result<()> {
        for (provider, budget, usage) in [
            (Provider::OpenAi, "max_completion_tokens", true),
            (Provider::OpenRouter, "max_completion_tokens", false),
            (Provider::Ollama, "max_tokens", true),
            (Provider::Custom, "max_tokens", false),
        ] {
            let body = body(flavour(provider), "m", &[]);
            let other = if budget == "max_tokens" {
                "max_completion_tokens"
            } else {
                "max_tokens"
            };
            ensure!(
                body[budget] == MAX_TOKENS && body.get(other).is_none(),
                "{provider:?}: {body}"
            );
            ensure!(
                body.get("stream_options").is_some() == usage,
                "{provider:?}: {body}"
            );
        }
        Ok(())
    }

    fn chunk(delta: &str, finish: &str) -> String {
        format!(
            "data: {{\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{delta},\"finish_reason\":{finish}}}]}}\n\n"
        )
    }

    fn read(body: &str, size: usize) -> Result<String> {
        let (_tx, rx) = stream::canned(body, size, true);
        Ok(stream::quietly(|sink| read_stream(OPENAI, &rx, stream::LIMITS, sink)).0?)
    }

    fn normal() -> String {
        chunk(r#"{"role":"assistant","content":""}"#, "null")
            + &chunk(r#"{"content":"<file name=\"main"}"#, "null")
            + &chunk(r#"{"content":".glsl\">café "}"#, "null")
            + &chunk(r#"{"content":"</file>"}"#, "null")
            + &chunk("{}", r#""stop""#)
            + "data: {\"choices\":[],\"usage\":{\"total_tokens\":9}}\n\n"
            + "data: [DONE]\n\n"
    }

    #[test]
    fn a_normal_answer_in_many_chunks_gives_its_text() -> Result<()> {
        let body = normal();
        for size in [1, 4, 19, 100, body.len()] {
            let reply = read(&body, size)?;
            ensure!(
                reply == "<file name=\"main.glsl\">caf\u{e9} </file>",
                "chunks of {size}: {reply}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_refusal_is_an_error_carrying_its_words() -> Result<()> {
        let body = chunk(r#"{"role":"assistant","refusal":"I cannot "}"#, "null")
            + &chunk(r#"{"refusal":"help with that"}"#, "null")
            + &chunk("{}", r#""stop""#)
            + "data: [DONE]\n\n";
        let got = read(&body, 8);
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("I cannot help with that")),
            "{got:?}"
        );
        Ok(())
    }

    #[test]
    fn length_content_filter_and_empty_answers_are_errors() -> Result<()> {
        let cases = [
            (
                chunk(r#"{"content":"<file"}"#, "null") + &chunk("{}", r#""length""#),
                "cut off",
            ),
            (chunk("{}", r#""content_filter""#), "content filter"),
            (
                chunk(r#"{"role":"assistant"}"#, "null") + &chunk("{}", r#""stop""#),
                "no text",
            ),
        ];
        for (body, expected) in cases {
            let got = read(&(body + "data: [DONE]\n\n"), 11);
            ensure!(
                got.as_ref()
                    .err()
                    .is_some_and(|e| e.to_string().contains(expected)),
                "expected {expected:?}: {got:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn an_error_event_mid_stream_is_an_error_naming_its_type() -> Result<()> {
        let body = chunk(r#"{"content":"<file"}"#, "null")
            + "data: {\"error\":{\"type\":\"server_error\",\"message\":\"The server had an error\"}}\n\n";
        let got = read(&body, 6);
        ensure!(
            got.as_ref().err().is_some_and(|e| {
                let text = e.to_string();
                text.contains("part-way") && text.contains("server_error")
            }),
            "{got:?}"
        );
        Ok(())
    }

    #[test]
    fn a_truncated_stream_is_an_error_not_a_short_answer() -> Result<()> {
        // Closed cleanly after some text, with no finish_reason and no
        // [DONE]: the answer must not be used.
        let body = chunk(r#"{"content":"<file name="}"#, "null");
        let got = read(&body, 10);
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("before its finish_reason")),
            "{got:?}"
        );
        // Cut in the middle of a chunk's JSON.
        let cut = &body[..body.len() - 25];
        let got = read(cut, 10);
        ensure!(got.is_err(), "a cut chunk is not an answer: {got:?}");
        Ok(())
    }

    #[test]
    fn a_stalled_stream_hits_the_idle_deadline() -> Result<()> {
        let body = chunk(r#"{"content":"<file"}"#, "null");
        let (_tx, rx) = stream::canned(&body, 32, false);
        let limits = stream::Limits {
            idle: std::time::Duration::from_millis(80),
            total: std::time::Duration::from_secs(30),
            ..stream::LIMITS
        };
        let got = stream::quietly(|sink| read_stream(OPENAI, &rx, limits, sink)).0;
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("idle timeout")),
            "{got:?}"
        );
        Ok(())
    }

    #[test]
    fn a_non_200_answer_names_the_api_error() -> Result<()> {
        let api = http_error(
            401,
            r#"{"error":{"type":"invalid_request_error","message":"Incorrect API key"}}"#,
        );
        ensure!(
            api.to_string().contains("invalid_request_error"),
            "an API error names its type: {api}"
        );
        let html = http_error(502, "<html>bad gateway</html>");
        ensure!(html.to_string().contains("not JSON"), "{html}");
        Ok(())
    }

    #[test]
    fn the_request_asks_for_a_stream() -> Result<()> {
        let body = body(OPENAI, "gpt-5", &[]);
        ensure!(body["stream"] == true, "stream: {body}");
        Ok(())
    }

    #[test]
    fn an_unknown_finish_reason_is_an_error_naming_it() -> Result<()> {
        let body = chunk(r#"{"content":"partial"}"#, "null")
            + &chunk("{}", r#""function_call""#)
            + "data: [DONE]\n\n";
        let Err(error) = read(&body, body.len()) else {
            anyhow::bail!("an unknown finish_reason was accepted as success");
        };
        ensure!(error.to_string().contains("function_call"), "{error}");
        Ok(())
    }

    #[test]
    fn usage_is_read_from_the_last_chunk() -> Result<()> {
        let body = chunk(
            r#"{"content":"<file name=\"main.glsl\">x</file>"}"#,
            r#""stop""#,
        ) + "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":900,\"completion_tokens\":40}}\n\n"
            + "data: [DONE]\n\n";
        let (_tx, rx) = stream::canned(&body, 50, true);
        let (read, usage) = stream::quietly(|sink| read_stream(OPENAI, &rx, stream::LIMITS, sink));
        read?;
        ensure!(
            usage
                == Usage {
                    input: 900,
                    output: 40
                },
            "{:?}",
            usage
        );
        Ok(())
    }
}

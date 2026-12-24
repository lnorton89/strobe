// ============================================================================
// Module:       strobe_llm::anthropic
// Description:  The Anthropic Messages API as an `Author`: raw HTTPS with
//               ureq (no Rust SDK exists).
//
// Dependencies: serde_json; crate::{author, cancel, error, http, key,
//               provider, stream}
// ============================================================================

//! Claude through `POST /v1/messages`.
//!
//! - **Key**: the caller's, sent only as the `x-api-key` header, never
//!   logged, never written, never in an error (BYOK,
//!   `docs/LLM_SHADER_CREATION.md`).
//! - **Request**: the model, the caller's
//!   system prompt, every turn so far, `output_config.effort` `high`, and
//!   adaptive thinking left at the model's default (it is always on for
//!   Opus 5.5; a thinking budget would be refused). On the models that
//!   take it, `fallbacks: "default"` with its beta header, so a safety
//!   classifier's false positive is rerun on a fallback model instead of
//!   ending the run.
//! - **History is append-only**: each reply's `content` blocks, thinking
//!   included, are replayed unchanged on the next request, as the API asks.
//! - **Reply**: the text blocks joined. A `refusal` or a `max_tokens` stop is
//!   an error naming it.
//!
//! The answer is **streamed** (`"stream": true`, server-sent events, D864):
//! `content_block_start`, `content_block_delta` (`text_delta`,
//! `thinking_delta`, `signature_delta`) and `message_delta` are assembled
//! into the same content blocks a blocking reply holds, `message_stop` ends
//! it, and an `error` event or a stream that ends without `message_stop` is
//! an error. `max_tokens` leaves room for the thinking and a whole shader.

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
const PATH: &str = "/v1/messages";
/// The API version sent.
pub(crate) const VERSION: &str = "2026-10-21";
/// The beta that turns on `fallbacks: "default"`.
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// Room for thinking and a whole scene.
const MAX_TOKENS: u32 = 32_000;

/// A conversation with one Claude model.
pub struct Anthropic {
    key: ApiKey,
    model: String,
    url: String,
    max_tokens: u32,
    system: String,
    messages: Vec<Value>,
    usage: Usage,
}

impl Anthropic {
    /// For `model` with `key`, at `base_url` or the Claude API.
    pub fn new(key: ApiKey, model: &str, base_url: Option<&str>) -> Result<Self, Error> {
        let base = provider::base_url(Provider::Anthropic, base_url, true)?;
        Ok(Self {
            key,
            model: provider::model_name(model)?.to_owned(),
            url: format!("{base}{PATH}"),
            max_tokens: MAX_TOKENS,
            system: String::new(),
            messages: Vec::new(),
            usage: Usage::default(),
        })
    }

    /// With room for `max_tokens` of answer, or the default for `None`.
    pub fn with_max_tokens(mut self, max_tokens: Option<u32>) -> Result<Self, Error> {
        if let Some(most) = provider::budget(max_tokens)? {
            self.max_tokens = most;
        }
        Ok(self)
    }
}

/// Whether `model` takes `fallbacks: "default"` on the Claude API: the
/// models it is documented for, by exact ID, so a model not on the list
/// (the first Fable 5, a new one) is not sent a field it may refuse.
fn takes_fallbacks(model: &str) -> bool {
    [
        "claude-fable-5-2",
        "claude-fable-5-1",
        "claude-opus-5-5",
        "claude-opus-5",
        "claude-sonnet-5-5",
    ]
    .contains(&model)
}

/// One turn's parts as Messages API content blocks.
fn content(turn: &[Part]) -> Vec<Value> {
    turn.iter()
        .map(|part| match part {
            Part::Text(text) => json!({ "type": "text", "text": text }),
            Part::Image { media_type, base64 } => json!({
                "type": "image",
                "source": { "type": "base64", "media_type": media_type, "data": base64 },
            }),
        })
        .collect()
}

/// The request body.
fn body(model: &str, max_tokens: u32, system: &str, messages: &[Value]) -> Value {
    let mut body = json!({
        "model": model,
        "max_tokens": max_tokens,
        "system": system,
        "messages": messages,
        "output_config": { "effort": "high" },
        "stream": true,
    });
    if takes_fallbacks(model)
        && let Some(object) = body.as_object_mut()
    {
        object.insert("fallbacks".to_owned(), json!("default"));
    }
    body
}

/// Judges a whole message, built by hand from a stream: its content blocks
/// (to replay) and its text, or an error saying why there is no usable
/// answer.
fn read_message(value: &Value, max_tokens: u32) -> Result<(Value, String), Error> {
    match value.get("stop_reason").and_then(Value::as_str) {
        Some("refusal") => {
            let category = value
                .pointer("/stop_details/category")
                .and_then(Value::as_str)
                .unwrap_or("unstated");
            return Err(Error::Refused(format!(
                "the model declined (refusal, category {category})"
            )));
        }
        Some("max_tokens") => {
            return Err(Error::Truncated(format!(
                "the answer was cut off at max_tokens ({max_tokens})"
            )));
        }
        // `pause_turn` is a long turn the API paused; its text so far is
        // the answer this client can use. No reason at all is tolerated.
        Some("end_turn" | "stop_sequence" | "pause_turn") | None => {}
        Some(other) => {
            return Err(Error::Other(format!(
                "the model stopped for a reason this client does not accept (stop_reason {other})"
            )));
        }
    }
    let blocks = value.get("content").cloned().unwrap_or_else(|| json!([]));
    let text = blocks
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default();
    if text.trim().is_empty() {
        // Kept, the empty turn would make the next request a 400.
        let reason = value
            .get("stop_reason")
            .and_then(Value::as_str)
            .unwrap_or("unstated");
        return Err(Error::Other(format!(
            "the model answered with no text (stop_reason {reason})"
        )));
    }
    Ok((blocks, text))
}

/// A non-200 answer as one sentence.
fn http_error(status: u16, text: &str) -> Error {
    http::error_from_body(status, text, "/error/type", "/error/message")
}

/// A message being assembled from stream events.
#[derive(Default)]
struct Assembly {
    blocks: Vec<Value>,
    stop_reason: Option<String>,
    category: Option<String>,
    stopped: bool,
    chars: usize,
    /// Answer text the last event added.
    fresh: String,
    usage: Usage,
}

impl Assembly {
    /// Appends `piece` to the string field `field` of block `index`.
    fn append(&mut self, index: usize, field: &str, piece: &str) -> Result<(), Error> {
        let Some(block) = self.blocks.get_mut(index).and_then(Value::as_object_mut) else {
            return Err(Error::Other(format!(
                "the Anthropic stream sent a delta for block {index}, which was never started"
            )));
        };
        let mut joined = block
            .get(field)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        joined.push_str(piece);
        block.insert(field.to_owned(), Value::String(joined));
        Ok(())
    }

    /// Takes one event.
    fn event(&mut self, event: &Event) -> Result<Flow, Error> {
        let value = stream::json_data("Anthropic", event)?;
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .or(event.name.as_deref())
            .unwrap_or_default();
        match kind {
            "content_block_start" => {
                let index = block_index(&value)?;
                if index != self.blocks.len() {
                    return Err(Error::Other(format!(
                        "the Anthropic stream started block {index} when {} was next",
                        self.blocks.len()
                    )));
                }
                self.blocks.push(
                    value
                        .get("content_block")
                        .cloned()
                        .unwrap_or_else(|| json!({})),
                );
            }
            "content_block_delta" => {
                let index = block_index(&value)?;
                let delta = value.get("delta").cloned().unwrap_or_else(|| json!({}));
                let piece = |key: &str| delta.get(key).and_then(Value::as_str).unwrap_or_default();
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        self.chars += piece("text").chars().count();
                        self.append(index, "text", piece("text"))?;
                        self.fresh.push_str(piece("text"));
                    }
                    Some("thinking_delta") => self.append(index, "thinking", piece("thinking"))?,
                    Some("signature_delta") => {
                        self.append(index, "signature", piece("signature"))?;
                    }
                    // Tool input and citations are not asked for, and a delta
                    // kind this client does not know has nothing to replay.
                    Some(_) | None => {}
                }
            }
            "message_delta" => {
                // Cumulative: the last one says what the answer came to.
                self.count(&value, "/usage");
                if let Some(reason) = value.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    self.stop_reason = Some(reason.to_owned());
                }
                let category = value
                    .pointer("/delta/stop_details/category")
                    .or_else(|| value.pointer("/stop_details/category"))
                    .and_then(Value::as_str);
                if let Some(category) = category {
                    self.category = Some(category.to_owned());
                }
            }
            "message_stop" => {
                self.stopped = true;
                return Ok(Flow::Done);
            }
            "error" => {
                return Err(stream::stream_error(
                    "Anthropic",
                    &value,
                    "/error/type",
                    "/error/message",
                ));
            }
            "message_start" => self.count(&value, "/message/usage"),
            // A `ping` is a keep-alive, `content_block_stop` closes a block
            // already complete, and a future event kind is skipped, as the
            // API's versioning promises it may be.
            _ => {}
        }
        Ok(Flow::Continue)
    }

    /// Notes the token counts at `at`, which a later event may restate.
    fn count(&mut self, value: &Value, at: &str) {
        let read = |key: &str| {
            value
                .pointer(&format!("{at}/{key}"))
                .and_then(Value::as_u64)
        };
        // Cached input is billed too, at its own rate, so it is counted.
        let input: u64 = [
            "input_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
        ]
        .iter()
        .filter_map(|key| read(key))
        .sum();
        if input > 0 {
            self.usage.input = input;
        }
        if let Some(output) = read("output_tokens") {
            self.usage.output = output;
        }
    }

    /// The stream is over: the message, or why it is not usable.
    fn finish(self, max_tokens: u32) -> Result<(Value, String), Error> {
        if !self.stopped {
            return Err(Error::Truncated(format!(
                "the Anthropic stream ended before message_stop, so the answer is cut short \
                 ({} chars of text had arrived)",
                self.chars
            )));
        }
        let mut message = json!({ "content": self.blocks, "stop_reason": self.stop_reason });
        if let (Some(category), Some(object)) = (self.category, message.as_object_mut()) {
            object.insert("stop_details".to_owned(), json!({ "category": category }));
        }
        read_message(&message, max_tokens)
    }
}

/// The `index` of a block event.
fn block_index(value: &Value) -> Result<usize, Error> {
    value
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|index| usize::try_from(index).ok())
        .ok_or_else(|| {
            Error::Other("the Anthropic stream sent a block event with no index".to_owned())
        })
}

/// Reads a whole stream: the content blocks (to replay) and the text.
fn read_stream(
    rx: &Receiver<stream::Msg>,
    limits: stream::Limits,
    max_tokens: u32,
    sink: &mut Sink<'_>,
) -> Result<(Value, String), Error> {
    let mut assembly = Assembly::default();
    let cancel = sink.cancel.clone();
    let ran = stream::run(rx, "Anthropic", limits, &cancel, |event| {
        let flow = assembly.event(event)?;
        sink.event(&std::mem::take(&mut assembly.fresh), assembly.chars);
        Ok(flow)
    });
    // Billed whether or not the answer was usable.
    sink.usage = assembly.usage;
    ran?;
    assembly.finish(max_tokens)
}

impl Author for Anthropic {
    fn describe(&self) -> String {
        format!("Anthropic {}", self.model)
    }

    fn usage(&self) -> Usage {
        self.usage
    }

    fn start(&mut self, system: &str) {
        system.clone_into(&mut self.system);
        self.messages.clear();
    }

    fn send(
        &mut self,
        turn: Vec<Part>,
        cancel: &CancelToken,
        on_update: &mut dyn FnMut(Update<'_>),
    ) -> Result<String, Error> {
        self.messages
            .push(json!({ "role": "user", "content": content(&turn) }));
        let max_tokens = self.max_tokens;
        let body = body(&self.model, max_tokens, &self.system, &self.messages);
        let mut headers = vec![
            ("x-api-key", self.key.expose()),
            ("anthropic-version", VERSION),
        ];
        if takes_fallbacks(&self.model) {
            headers.push(("anthropic-beta", FALLBACK_BETA));
        }
        let request = stream::Request {
            url: &self.url,
            headers: &headers,
            body: &body,
            http_error,
        };
        let mut sink = Sink::new("Anthropic", cancel, on_update);
        let outcome = stream::open(&request, &mut sink)
            .and_then(|rx| read_stream(&rx, stream::LIMITS, max_tokens, &mut sink));
        self.usage = self.usage.plus(sink.usage);
        match outcome {
            Ok((blocks, text)) => {
                self.messages
                    .push(json!({ "role": "assistant", "content": blocks }));
                Ok(text)
            }
            Err(error) => {
                // The turn got no answer: take it back, so a retry does not
                // send two user turns in a row.
                self.messages.pop();
                Err(error.redacted(Some(&self.key)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, ensure};

    #[test]
    fn the_body_carries_the_image_the_effort_and_fallbacks() -> Result<()> {
        let turn = vec![
            Part::Image {
                media_type: "image/jpeg".to_owned(),
                base64: "AAAA".to_owned(),
            },
            Part::Text("Make a scene.".to_owned()),
        ];
        let messages = vec![json!({ "role": "user", "content": content(&turn) })];
        let body = body("claude-opus-5-5", MAX_TOKENS, "the skill", &messages);
        ensure!(body["system"] == "the skill", "system prompt: {body}");
        ensure!(body["output_config"]["effort"] == "high", "effort: {body}");
        ensure!(
            body["fallbacks"] == "default",
            "fallbacks on Opus 5.5: {body}"
        );
        ensure!(
            body.get("thinking").is_none(),
            "no thinking config on Opus 5.5: {body}"
        );
        ensure!(
            body["messages"][0]["content"][0]["source"]["data"] == "AAAA"
                && body["messages"][0]["content"][0]["source"]["media_type"] == "image/jpeg",
            "the image block: {body}"
        );
        for model in ["claude-haiku-5-5", "claude-fable-5"] {
            let other = super::body(model, MAX_TOKENS, "s", &messages);
            ensure!(
                other.get("fallbacks").is_none(),
                "no fallbacks on {model}, which is not documented to take them: {other}"
            );
        }
        Ok(())
    }

    /// One SSE event as the API writes it.
    fn sse(name: &str, data: &str) -> String {
        format!("event: {name}\ndata: {data}\n\n")
    }

    fn start(index: usize, block: &str) -> String {
        sse(
            "content_block_start",
            &format!(r#"{{"type":"content_block_start","index":{index},"content_block":{block}}}"#),
        )
    }

    fn delta(index: usize, delta: &str) -> String {
        sse(
            "content_block_delta",
            &format!(r#"{{"type":"content_block_delta","index":{index},"delta":{delta}}}"#),
        )
    }

    fn end(reason: &str, details: &str) -> String {
        sse(
            "message_delta",
            &format!(
                r#"{{"type":"message_delta","delta":{{"stop_reason":"{reason}"{details}}},"usage":{{"output_tokens":9}}}}"#
            ),
        ) + &sse("message_stop", r#"{"type":"message_stop"}"#)
    }

    fn opening() -> String {
        sse(
            "message_start",
            r#"{"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","content":[],"stop_reason":null}}"#,
        ) + &sse("ping", r#"{"type":"ping"}"#)
    }

    /// Reads `body` cut into `size`-byte chunks, ended cleanly.
    fn read(body: &str, size: usize) -> Result<(Value, String)> {
        let (_tx, rx) = stream::canned(body, size, true);
        Ok(stream::quietly(|sink| read_stream(&rx, stream::LIMITS, MAX_TOKENS, sink)).0?)
    }

    fn normal() -> String {
        opening()
            + &start(0, r#"{"type":"thinking","thinking":"","signature":""}"#)
            + &delta(0, r#"{"type":"thinking_delta","thinking":"Let me "}"#)
            + &delta(0, r#"{"type":"thinking_delta","thinking":"think."}"#)
            + &delta(0, r#"{"type":"signature_delta","signature":"EqQB"}"#)
            + &sse(
                "content_block_stop",
                r#"{"type":"content_block_stop","index":0}"#,
            )
            + &start(1, r#"{"type":"text","text":""}"#)
            + &delta(1, r#"{"type":"text_delta","text":"<file name=\"main"}"#)
            + &delta(1, r#"{"type":"text_delta","text":".glsl\">café "}"#)
            + &delta(1, r#"{"type":"text_delta","text":"</file>"}"#)
            + &sse(
                "content_block_stop",
                r#"{"type":"content_block_stop","index":1}"#,
            )
            + &end("end_turn", "")
    }

    #[test]
    fn a_normal_answer_in_many_chunks_gives_its_text_and_blocks_to_replay() -> Result<()> {
        let body = normal();
        for size in [1, 3, 17, 64, body.len()] {
            let (blocks, reply) = read(&body, size)?;
            ensure!(
                reply == "<file name=\"main.glsl\">caf\u{e9} </file>",
                "chunks of {size}: text assembled: {reply}"
            );
            let blocks = blocks.as_array().cloned().unwrap_or_default();
            ensure!(blocks.len() == 2, "both blocks kept for replay: {blocks:?}");
            ensure!(
                blocks[0]["thinking"] == "Let me think." && blocks[0]["signature"] == "EqQB",
                "the thinking block with its signature, as the API asks it back: {blocks:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_refusal_stop_names_its_category() -> Result<()> {
        let body = opening()
            + &end(
                "refusal",
                r#","stop_details":{"type":"refusal","category":"cyber"}"#,
            );
        let got = read(&body, 9);
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("refusal, category cyber")),
            "{got:?}"
        );
        Ok(())
    }

    #[test]
    fn a_max_tokens_stop_and_an_empty_answer_are_errors() -> Result<()> {
        let cut = opening()
            + &start(0, r#"{"type":"text","text":""}"#)
            + &delta(0, r#"{"type":"text_delta","text":"<file"}"#)
            + &end("max_tokens", "");
        let got = read(&cut, 11);
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("cut off at max_tokens")),
            "{got:?}"
        );
        // An answer with no text cannot be replayed (the API refuses an
        // assistant turn with empty content), so it is an error and the
        // user turn is taken back.
        for body in [
            opening() + &end("end_turn", ""),
            opening()
                + &start(0, r#"{"type":"thinking","thinking":"","signature":""}"#)
                + &delta(0, r#"{"type":"thinking_delta","thinking":"hm"}"#)
                + &end("end_turn", ""),
        ] {
            let got = read(&body, 13);
            ensure!(
                got.as_ref()
                    .err()
                    .is_some_and(|e| e.to_string().contains("no text")),
                "an empty answer is not used: {got:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn an_error_event_mid_stream_is_an_error_naming_its_type() -> Result<()> {
        let body = opening()
            + &start(0, r#"{"type":"text","text":""}"#)
            + &delta(0, r#"{"type":"text_delta","text":"<file"}"#)
            + &sse(
                "error",
                r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
            );
        let got = read(&body, 7);
        ensure!(
            got.as_ref().err().is_some_and(|e| {
                let text = e.to_string();
                text.contains("part-way") && text.contains("overloaded_error")
            }),
            "{got:?}"
        );
        Ok(())
    }

    #[test]
    fn a_truncated_stream_is_an_error_not_a_short_answer() -> Result<()> {
        // The connection closes cleanly after some text but before
        // message_stop: the answer must not be used as if it were whole.
        let body = opening()
            + &start(0, r#"{"type":"text","text":""}"#)
            + &delta(0, r#"{"type":"text_delta","text":"<file name="}"#);
        let got = read(&body, 10);
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("before message_stop")),
            "{got:?}"
        );
        // And one cut in the middle of an event's JSON.
        let cut = &body[..body.len() - 20];
        let got = read(cut, 10);
        ensure!(got.is_err(), "a cut event is not an answer: {got:?}");
        Ok(())
    }

    #[test]
    fn a_stalled_stream_hits_the_idle_deadline() -> Result<()> {
        let body = opening() + &start(0, r#"{"type":"text","text":""}"#);
        let (_tx, rx) = stream::canned(&body, 32, false);
        let limits = stream::Limits {
            idle: std::time::Duration::from_millis(80),
            total: std::time::Duration::from_secs(30),
            ..stream::LIMITS
        };
        let got = stream::quietly(|sink| read_stream(&rx, limits, MAX_TOKENS, sink)).0;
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
            r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
        );
        ensure!(
            api.to_string().contains("authentication_error"),
            "an API error names its type: {api}"
        );
        let html = http_error(502, "<html>bad gateway</html>");
        ensure!(html.to_string().contains("not JSON"), "{html}");
        Ok(())
    }

    #[test]
    fn the_request_asks_for_a_stream() -> Result<()> {
        let body = body("claude-opus-5-5", MAX_TOKENS, "s", &[]);
        ensure!(body["stream"] == true, "stream: {body}");
        Ok(())
    }

    #[test]
    fn an_unknown_stop_reason_is_an_error_naming_it() -> Result<()> {
        let body = opening()
            + &start(0, r#"{"type":"text","text":""}"#)
            + &delta(0, r#"{"type":"text_delta","text":"<file>"}"#)
            + &end("tool_use", "");
        let Err(error) = read(&body, body.len()) else {
            anyhow::bail!("an unknown stop_reason was accepted as success");
        };
        ensure!(error.to_string().contains("tool_use"), "{error}");
        for reason in ["end_turn", "stop_sequence", "pause_turn"] {
            let body = opening()
                + &start(0, r#"{"type":"text","text":""}"#)
                + &delta(0, r#"{"type":"text_delta","text":"ok"}"#)
                + &end(reason, "");
            let (_, text) = read(&body, body.len())?;
            ensure!(text == "ok", "{reason} is a success: {text}");
        }
        Ok(())
    }

    #[test]
    fn usage_is_read_from_the_start_and_the_last_delta() -> Result<()> {
        let body = sse(
            "message_start",
            r#"{"type":"message_start","message":{"usage":{"input_tokens":1200,"cache_read_input_tokens":300,"output_tokens":1}}}"#,
        ) + &start(0, r#"{"type":"text","text":""}"#)
            + &delta(0, r#"{"type":"text_delta","text":"hi"}"#)
            + &sse(
                "message_delta",
                r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":77}}"#,
            )
            + &sse("message_stop", r#"{"type":"message_stop"}"#);
        let (_tx, rx) = stream::canned(&body, 64, true);
        let (read, usage) =
            stream::quietly(|sink| read_stream(&rx, stream::LIMITS, MAX_TOKENS, sink));
        read?;
        ensure!(
            usage
                == Usage {
                    input: 1_500,
                    output: 77
                },
            "cached input counts, the last output total stands: {:?}",
            usage
        );
        Ok(())
    }
}

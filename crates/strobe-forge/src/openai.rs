// ============================================================================
// Module:       strobe_forge::openai
// Description:  OpenAI's Chat Completions API as an `Author`: the key from
//               the environment, the skill as the system message, the
//               picture as a data URL.
//
// Dependencies: anyhow, serde_json; crate::{author, http}
// ============================================================================

//! GPT through `POST /v1/chat/completions` (D600).
//!
//! - **Key**: `OPENAI_API_KEY`, read once, sent only as the `Authorization`
//!   header, never logged, never written, never in an error (BYOK). Unset
//!   refuses before anything runs.
//! - **Request**: the model, the skill as the `system` message, every turn so
//!   far, and `max_completion_tokens`. A picture is an `image_url` part
//!   holding a `data:` URL, so nothing is uploaded or hosted.
//! - **History is append-only**: the reply's text is replayed as the
//!   assistant's turn.
//! - **Reply**: streamed (`"stream": true`, D864): the `delta.content` pieces
//!   of `choices[0]` joined until `[DONE]`. A `delta.refusal`, a
//!   `content_filter` stop, a `length` stop, an `error` chunk or a stream
//!   that ends with neither `[DONE]` nor a `finish_reason` is an error
//!   naming it.
//!
//! **Not run against the real API** (backlog I-07): the shapes follow
//! OpenAI's documentation and are unit-tested with canned streams only.

use crate::author::{Author, Part, Usage};
use crate::http;
use crate::stream::{self, Event, Flow, Progress};
use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::sync::mpsc::Receiver;

/// The endpoint.
const URL: &str = "https://api.openai.com/v1/chat/completions";
/// The variable the key is read from.
const KEY_VAR: &str = "OPENAI_API_KEY";
/// Room for reasoning and a whole scene.
const MAX_TOKENS: u32 = 32_000;

/// A conversation with one OpenAI model.
pub(crate) struct OpenAi {
    key: String,
    model: String,
    messages: Vec<Value>,
    usage: Usage,
}

impl OpenAi {
    /// For `model`, with the key from `OPENAI_API_KEY`.
    pub(crate) fn from_env(model: &str) -> Result<Self> {
        let key = std::env::var(KEY_VAR).unwrap_or_default();
        if key.trim().is_empty() {
            return Err(anyhow!(
                "{KEY_VAR} is not set: `make` sends the picture to OpenAI with your own key \
                 (bring your own key); set it in the environment and run again"
            ));
        }
        Ok(Self {
            key: key.trim().to_owned(),
            model: model.to_owned(),
            messages: Vec::new(),
            usage: Usage::default(),
        })
    }
}

/// One turn's parts as Chat Completions content parts.
pub(crate) fn content(turn: &[Part]) -> Vec<Value> {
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
pub(crate) fn body(model: &str, messages: &[Value]) -> Value {
    json!({
        "model": model,
        "max_completion_tokens": MAX_TOKENS,
        "messages": messages,
        "stream": true,
        "stream_options": { "include_usage": true },
    })
}

/// Judges a whole answer, built by hand from a stream: the reply's text, or
/// an error saying why there is no usable answer.
pub(crate) fn read_answer(text: &str, refusal: &str, finish: Option<&str>) -> Result<String> {
    if !refusal.is_empty() {
        return Err(anyhow!(
            "the model declined (refusal): {}",
            http::bounded(refusal)
        ));
    }
    match finish {
        Some("length") => {
            return Err(anyhow!(
                "the answer was cut off at max_completion_tokens ({MAX_TOKENS})"
            ));
        }
        Some("content_filter") => {
            return Err(anyhow!(
                "the answer was withheld by OpenAI's content filter"
            ));
        }
        Some("stop") | None => {}
        Some(other) => {
            return Err(anyhow!(
                "the model stopped for a reason this client does not accept (finish_reason {other})"
            ));
        }
    }
    if text.trim().is_empty() {
        // Kept, the empty turn would be replayed as the assistant's answer.
        return Err(anyhow!(
            "the model answered with no text (finish_reason {})",
            finish.unwrap_or("unstated")
        ));
    }
    Ok(text.to_owned())
}

/// A non-200 answer as one sentence.
fn http_error(status: u16, text: &str) -> anyhow::Error {
    http::error_from_body(status, text, "/error/type", "/error/message")
}

/// An answer being assembled from `chat.completion.chunk` events.
#[derive(Default)]
struct Assembly {
    text: String,
    refusal: String,
    finish: Option<String>,
    done: bool,
    chars: usize,
    usage: Usage,
}

impl Assembly {
    /// Takes one event: a chunk, an error, or the `[DONE]` sentinel.
    fn event(&mut self, event: &Event) -> Result<Flow> {
        if event.data.trim() == "[DONE]" {
            self.done = true;
            return Ok(Flow::Done);
        }
        let value = stream::json_data("OpenAI", event)?;
        if value.get("error").is_some_and(|error| !error.is_null()) {
            return Err(stream::stream_error(
                "OpenAI",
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
    fn finish(self) -> Result<String> {
        // `[DONE]` is the end marker; a server that closes right after the
        // chunk with a `finish_reason` has also said it was whole.
        if !self.done && self.finish.is_none() {
            return Err(anyhow!(
                "the OpenAI stream ended before its finish_reason, so the answer is cut short \
                 ({} chars of text had arrived)",
                self.chars
            ));
        }
        read_answer(&self.text, &self.refusal, self.finish.as_deref())
    }
}

/// Reads a whole stream: the reply's text.
pub(crate) fn read_stream(
    rx: &Receiver<stream::Msg>,
    limits: stream::Limits,
    progress: &mut Progress,
) -> Result<String> {
    let mut assembly = Assembly::default();
    let ran = stream::run(rx, "OpenAI", limits, |event| {
        let flow = assembly.event(event)?;
        progress.update(assembly.chars);
        Ok(flow)
    });
    progress.usage = assembly.usage;
    ran?;
    assembly.finish()
}

impl Author for OpenAi {
    fn describe(&self) -> String {
        format!("OpenAI {}", self.model)
    }

    fn usage(&self) -> Usage {
        self.usage
    }

    fn start(&mut self, system: &str) {
        self.messages = vec![json!({ "role": "system", "content": system })];
    }

    fn send(&mut self, turn: Vec<Part>) -> Result<String> {
        self.messages
            .push(json!({ "role": "user", "content": content(&turn) }));
        let body = body(&self.model, &self.messages);
        let bearer = format!("Bearer {}", self.key);
        let mut progress = Progress::new("OpenAI");
        let outcome = stream::open(
            "OpenAI",
            URL,
            &[("authorization", bearer.as_str())],
            &body,
            http_error,
        )
        .and_then(|rx| read_stream(&rx, stream::LIMITS, &mut progress));
        self.usage = self.usage.plus(progress.usage);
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
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::ensure;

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
        let body = body("gpt-5", &messages);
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

    fn chunk(delta: &str, finish: &str) -> String {
        format!(
            "data: {{\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{delta},\"finish_reason\":{finish}}}]}}\n\n"
        )
    }

    fn read(body: &str, size: usize) -> Result<String> {
        let (_tx, rx) = stream::canned(body, size, true);
        read_stream(&rx, stream::LIMITS, &mut Progress::new("Test"))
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
        let got = read_stream(&rx, limits, &mut Progress::new("Test"));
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
        let body = body("gpt-5", &[]);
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
        let mut progress = Progress::new("Test");
        read_stream(&rx, stream::LIMITS, &mut progress)?;
        ensure!(
            progress.usage
                == Usage {
                    input: 900,
                    output: 40
                },
            "{:?}",
            progress.usage
        );
        Ok(())
    }
}

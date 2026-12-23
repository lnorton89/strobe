// ============================================================================
// Module:       strobe_forge::google
// Description:  Google's Gemini `generateContent` API as an `Author`: the key
//               from the environment, the skill as the system instruction,
//               the picture inline.
//
// Dependencies: anyhow, serde_json; crate::{author, http}
// ============================================================================

//! Gemini through `POST /v1beta/models/<model>:streamGenerateContent?alt=sse`
//! (D600, streamed in D864).
//!
//! - **Key**: `GEMINI_API_KEY`, else `GOOGLE_API_KEY`, read once, sent only
//!   as the `x-goog-api-key` header (never in the URL, which an error or a
//!   log could repeat), never logged, never written (BYOK). Unset refuses
//!   before anything runs.
//! - **Request**: the skill as `systemInstruction`, every turn so far
//!   (Gemini calls the assistant `model`), and `maxOutputTokens`. A picture
//!   is an `inline_data` part, so nothing is uploaded.
//! - **Reply**: each server-sent event is a `GenerateContentResponse` chunk;
//!   the text parts of `candidates[0]` are joined, thinking parts
//!   (`thought: true`) left out. A blocked prompt, a `SAFETY`-type stop, a
//!   `MAX_TOKENS` stop, an `error` object in place of a chunk or a stream
//!   that ends before any `finishReason` is an error naming it (the stream
//!   has no end sentinel of its own).
//!
//! **Not run against the real API** (backlog I-07): the shapes follow
//! Google's documentation and are unit-tested with canned streams only.

use crate::author::{Author, Part, Usage};
use crate::http;
use crate::stream::{self, Event, Flow, Progress};
use anyhow::{Result, anyhow, ensure};
use serde_json::{Value, json};
use std::sync::mpsc::Receiver;

/// The endpoint, before the model.
const BASE: &str = "https://generativelanguage.googleapis.com/v1beta/models/";
/// The variables the key is read from, in order.
const KEY_VARS: [&str; 2] = ["GEMINI_API_KEY", "GOOGLE_API_KEY"];
/// Room for thinking and a whole scene.
const MAX_TOKENS: u32 = 32_000;

/// A conversation with one Gemini model.
pub(crate) struct Google {
    key: String,
    model: String,
    system: String,
    contents: Vec<Value>,
    usage: Usage,
}

impl Google {
    /// For `model`, with the key from `GEMINI_API_KEY` or `GOOGLE_API_KEY`.
    pub(crate) fn from_env(model: &str) -> Result<Self> {
        let key = KEY_VARS
            .iter()
            .filter_map(|var| std::env::var(var).ok())
            .map(|key| key.trim().to_owned())
            .find(|key| !key.is_empty());
        let Some(key) = key else {
            return Err(anyhow!(
                "neither {} nor {} is set: `make` sends the picture to Google with your own key \
                 (bring your own key); set one in the environment and run again",
                KEY_VARS[0],
                KEY_VARS[1]
            ));
        };
        let model = model_id(model)?;
        Ok(Self {
            key,
            model: model.to_owned(),
            system: String::new(),
            contents: Vec::new(),
            usage: Usage::default(),
        })
    }
}

/// `model` as it goes in the URL path (a leading `models/` dropped), or an
/// error when it could reach beyond the path.
fn model_id(model: &str) -> Result<&str> {
    let model = model.strip_prefix("models/").unwrap_or(model);
    ensure!(
        !model.is_empty()
            && model
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')),
        "the model name {model:?} is not a Gemini model id (letters, digits, `.`, `-`, `_`)"
    );
    Ok(model)
}

/// One turn's parts as Gemini parts.
pub(crate) fn parts(turn: &[Part]) -> Vec<Value> {
    turn.iter()
        .map(|part| match part {
            Part::Text(text) => json!({ "text": text }),
            Part::Image { media_type, base64 } => json!({
                "inline_data": { "mime_type": media_type, "data": base64 },
            }),
        })
        .collect()
}

/// The request body.
pub(crate) fn body(system: &str, contents: &[Value]) -> Value {
    json!({
        "systemInstruction": { "parts": [{ "text": system }] },
        "contents": contents,
        "generationConfig": { "maxOutputTokens": MAX_TOKENS },
    })
}

/// The streaming endpoint for `model`: server-sent events, and the key not
/// in it.
fn stream_url(model: &str) -> String {
    format!("{BASE}{model}:streamGenerateContent?alt=sse")
}

/// Judges a whole answer, built by hand from a stream: the reply's text, or
/// an error saying why there is no usable answer.
pub(crate) fn read_answer(
    text: &str,
    finish: Option<&str>,
    block_reason: Option<&str>,
) -> Result<String> {
    if let Some(reason) = block_reason {
        return Err(anyhow!("the prompt was blocked (blockReason {reason})"));
    }
    match finish {
        Some("MAX_TOKENS") => {
            return Err(anyhow!(
                "the answer was cut off at maxOutputTokens ({MAX_TOKENS})"
            ));
        }
        Some(
            reason @ ("SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII"
            | "IMAGE_SAFETY"),
        ) => {
            return Err(anyhow!("the model declined (finishReason {reason})"));
        }
        Some("STOP") | None => {}
        Some(other) => {
            return Err(anyhow!(
                "the model stopped for a reason this client does not accept (finishReason {other})"
            ));
        }
    }
    if text.trim().is_empty() {
        // Kept, the empty turn would be replayed as the model's answer.
        return Err(anyhow!(
            "the model answered with no text (finishReason {})",
            finish.unwrap_or("unstated")
        ));
    }
    Ok(text.to_owned())
}

/// A non-200 answer as one sentence.
fn http_error(status: u16, text: &str) -> anyhow::Error {
    http::error_from_body(status, text, "/error/status", "/error/message")
}

/// An answer being assembled from the stream's `GenerateContentResponse`
/// chunks.
#[derive(Default)]
struct Assembly {
    text: String,
    finish: Option<String>,
    block_reason: Option<String>,
    chars: usize,
    usage: Usage,
}

impl Assembly {
    /// Takes one chunk (or an `error` object sent in its place).
    fn event(&mut self, event: &Event) -> Result<Flow> {
        let value = stream::json_data("Google", event)?;
        if value.get("error").is_some_and(|error| !error.is_null()) {
            return Err(stream::stream_error(
                "Google",
                &value,
                "/error/status",
                "/error/message",
            ));
        }
        if let Some(reason) = value
            .pointer("/promptFeedback/blockReason")
            .and_then(Value::as_str)
        {
            self.block_reason = Some(reason.to_owned());
        }
        // Restated, running, in every chunk: the last one is the total.
        if let Some(meta) = value.get("usageMetadata") {
            let read = |key: &str| meta.get(key).and_then(Value::as_u64).unwrap_or(0);
            self.usage = Usage {
                input: read("promptTokenCount"),
                // Thinking is billed as output and counted apart.
                output: read("candidatesTokenCount") + read("thoughtsTokenCount"),
            };
        }
        let Some(candidate) = value.pointer("/candidates/0") else {
            return Ok(Flow::Continue);
        };
        if let Some(parts) = candidate
            .pointer("/content/parts")
            .and_then(Value::as_array)
        {
            for part in parts {
                if part.get("thought").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                if let Some(piece) = part.get("text").and_then(Value::as_str) {
                    self.chars += piece.chars().count();
                    self.text.push_str(piece);
                }
            }
        }
        if let Some(finish) = candidate.get("finishReason").and_then(Value::as_str) {
            self.finish = Some(finish.to_owned());
        }
        Ok(Flow::Continue)
    }

    /// The stream is over: the text, or why it is not usable.
    fn finish(self) -> Result<String> {
        // The stream has no sentinel: the last chunk carries `finishReason`
        // (or the prompt was blocked), and a body that ends without either
        // was cut.
        if self.finish.is_none() && self.block_reason.is_none() {
            return Err(anyhow!(
                "the Google stream ended before a finishReason, so the answer is cut short \
                 ({} chars of text had arrived)",
                self.chars
            ));
        }
        read_answer(
            &self.text,
            self.finish.as_deref(),
            self.block_reason.as_deref(),
        )
    }
}

/// Reads a whole stream: the reply's text.
pub(crate) fn read_stream(
    rx: &Receiver<stream::Msg>,
    limits: stream::Limits,
    progress: &mut Progress,
) -> Result<String> {
    let mut assembly = Assembly::default();
    let ran = stream::run(rx, "Google", limits, |event| {
        let flow = assembly.event(event)?;
        progress.update(assembly.chars);
        Ok(flow)
    });
    progress.usage = assembly.usage;
    ran?;
    assembly.finish()
}

impl Author for Google {
    fn describe(&self) -> String {
        format!("Google {}", self.model)
    }

    fn usage(&self) -> Usage {
        self.usage
    }

    fn start(&mut self, system: &str) {
        system.clone_into(&mut self.system);
        self.contents.clear();
    }

    fn send(&mut self, turn: Vec<Part>) -> Result<String> {
        self.contents
            .push(json!({ "role": "user", "parts": parts(&turn) }));
        let body = body(&self.system, &self.contents);
        let url = stream_url(&self.model);
        let mut progress = Progress::new("Google");
        let outcome = stream::open(
            "Google",
            &url,
            &[("x-goog-api-key", self.key.as_str())],
            &body,
            http_error,
        )
        .and_then(|rx| read_stream(&rx, stream::LIMITS, &mut progress));
        self.usage = self.usage.plus(progress.usage);
        match outcome {
            Ok(text) => {
                self.contents
                    .push(json!({ "role": "model", "parts": [{ "text": text }] }));
                Ok(text)
            }
            Err(error) => {
                // The turn got no answer: take it back, so a retry does not
                // send two user turns in a row.
                self.contents.pop();
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_carries_the_system_instruction_and_the_inline_picture() -> Result<()> {
        let turn = vec![
            Part::Image {
                media_type: "image/jpeg".to_owned(),
                base64: "AAAA".to_owned(),
            },
            Part::Text("Make a scene.".to_owned()),
        ];
        let contents = vec![json!({ "role": "user", "parts": parts(&turn) })];
        let body = body("the skill", &contents);
        ensure!(
            body["systemInstruction"]["parts"][0]["text"] == "the skill",
            "system: {body}"
        );
        ensure!(
            body["contents"][0]["parts"][0]["inline_data"]["data"] == "AAAA"
                && body["contents"][0]["parts"][0]["inline_data"]["mime_type"] == "image/jpeg",
            "the picture: {body}"
        );
        ensure!(
            body["generationConfig"]["maxOutputTokens"] == MAX_TOKENS,
            "the token budget: {body}"
        );
        Ok(())
    }

    fn chunk(parts: &str, finish: Option<&str>) -> String {
        let finish = finish.map_or_else(String::new, |f| format!(",\"finishReason\":\"{f}\""));
        format!(
            "data: {{\"candidates\":[{{\"content\":{{\"role\":\"model\",\"parts\":{parts}}}{finish},\"index\":0}}],\"usageMetadata\":{{\"totalTokenCount\":9}}}}\r\n\r\n"
        )
    }

    fn read(body: &str, size: usize) -> Result<String> {
        let (_tx, rx) = stream::canned(body, size, true);
        read_stream(&rx, stream::LIMITS, &mut Progress::new("Test"))
    }

    fn normal() -> String {
        chunk(r#"[{"text":"hmm","thought":true}]"#, None)
            + &chunk(r#"[{"text":"<file name=\"main"}]"#, None)
            + &chunk(r#"[{"text":".glsl\">café "}]"#, None)
            + &chunk(r#"[{"text":"</file>"}]"#, Some("STOP"))
    }

    #[test]
    fn a_normal_answer_in_many_chunks_joins_its_text_and_drops_thinking() -> Result<()> {
        let body = normal();
        for size in [1, 5, 23, 128, body.len()] {
            let reply = read(&body, size)?;
            ensure!(
                reply == "<file name=\"main.glsl\">caf\u{e9} </file>",
                "chunks of {size}: {reply}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_blocked_prompt_and_a_safety_stop_are_refusals() -> Result<()> {
        let blocked = "data: {\"promptFeedback\":{\"blockReason\":\"OTHER\"}}\n\n";
        let got = read(blocked, 9);
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("blockReason OTHER")),
            "{got:?}"
        );
        let safety = chunk(r#"[{"text":"I will "}]"#, None) + &chunk("[]", Some("SAFETY"));
        let got = read(&safety, 9);
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("finishReason SAFETY")),
            "{got:?}"
        );
        Ok(())
    }

    #[test]
    fn max_tokens_and_empty_answers_are_errors() -> Result<()> {
        let cases = [
            (
                chunk(r#"[{"text":"<file"}]"#, Some("MAX_TOKENS")),
                "cut off",
            ),
            (
                chunk(r#"[{"text":"hm","thought":true}]"#, Some("STOP")),
                "no text",
            ),
            (chunk("[]", Some("OTHER")), "OTHER"),
        ];
        for (body, expected) in cases {
            let got = read(&body, 13);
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
    fn an_error_event_mid_stream_is_an_error_naming_its_status() -> Result<()> {
        let body = chunk(r#"[{"text":"<file"}]"#, None)
            + "data: {\"error\":{\"code\":503,\"message\":\"The model is overloaded\",\"status\":\"UNAVAILABLE\"}}\n\n";
        let got = read(&body, 6);
        ensure!(
            got.as_ref().err().is_some_and(|e| {
                let text = e.to_string();
                text.contains("part-way") && text.contains("UNAVAILABLE")
            }),
            "{got:?}"
        );
        Ok(())
    }

    #[test]
    fn a_truncated_stream_is_an_error_not_a_short_answer() -> Result<()> {
        // Closed cleanly after some text, with no finishReason.
        let body = chunk(r#"[{"text":"<file name="}]"#, None);
        let got = read(&body, 10);
        ensure!(
            got.as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("before a finishReason")),
            "{got:?}"
        );
        // Cut in the middle of a chunk's JSON.
        let cut = &body[..body.len() - 40];
        let got = read(cut, 10);
        ensure!(got.is_err(), "a cut chunk is not an answer: {got:?}");
        Ok(())
    }

    #[test]
    fn a_stalled_stream_hits_the_idle_deadline() -> Result<()> {
        let body = chunk(r#"[{"text":"<file"}]"#, None);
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
            400,
            r#"{"error":{"code":400,"message":"API key not valid","status":"INVALID_ARGUMENT"}}"#,
        );
        ensure!(
            api.to_string().contains("INVALID_ARGUMENT"),
            "an API error names its status: {api}"
        );
        let html = http_error(502, "<html>bad gateway</html>");
        ensure!(html.to_string().contains("not JSON"), "{html}");
        Ok(())
    }

    #[test]
    fn the_stream_url_asks_for_sse_and_keeps_the_key_out_of_it() -> Result<()> {
        let url = stream_url("gemini-2.5-pro");
        ensure!(
            url == "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse",
            "{url}"
        );
        ensure!(!url.contains("key"), "the key is a header: {url}");
        Ok(())
    }

    #[test]
    fn a_model_name_cannot_reach_beyond_the_path() -> Result<()> {
        // The model is part of the URL path, so it is checked before it is
        // used (the key is a header and is not).
        for model in ["../v1/other", "a b", "", "models/", "m?key=x", "a/b"] {
            ensure!(model_id(model).is_err(), "{model:?} was accepted");
        }
        ensure!(
            model_id("models/gemini-2.5-pro")? == "gemini-2.5-pro",
            "the models/ prefix is dropped"
        );
        Ok(())
    }

    #[test]
    fn an_unknown_finish_reason_is_an_error_naming_it() -> Result<()> {
        let body = chunk(r#"[{"text":"partial"}]"#, Some("OTHER"));
        let Err(error) = read(&body, body.len()) else {
            anyhow::bail!("finishReason OTHER was accepted as success");
        };
        ensure!(error.to_string().contains("OTHER"), "{error}");
        Ok(())
    }

    #[test]
    fn usage_is_read_with_thinking_counted_as_output() -> Result<()> {
        let body = "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"x\"}]},\"finishReason\":\"STOP\",\"index\":0}],\"usageMetadata\":{\"promptTokenCount\":800,\"candidatesTokenCount\":30,\"thoughtsTokenCount\":200,\"totalTokenCount\":1030}}\r\n\r\n";
        let (_tx, rx) = stream::canned(body, 50, true);
        let mut progress = Progress::new("Test");
        read_stream(&rx, stream::LIMITS, &mut progress)?;
        ensure!(
            progress.usage
                == Usage {
                    input: 800,
                    output: 230
                },
            "{:?}",
            progress.usage
        );
        Ok(())
    }
}

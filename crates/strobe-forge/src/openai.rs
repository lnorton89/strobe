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
//! - **Reply**: `choices[0].message.content`. A `refusal` message, a
//!   `content_filter` stop or a `length` stop is an error naming it.
//!
//! **Not run against the real API** (backlog I-07): the shapes follow
//! OpenAI's documentation and are unit-tested with canned bodies only.

use crate::author::{Author, Part};
use crate::http;
use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::time::Duration;

/// The endpoint.
const URL: &str = "https://api.openai.com/v1/chat/completions";
/// The variable the key is read from.
const KEY_VAR: &str = "OPENAI_API_KEY";
/// Room for reasoning and a whole scene.
const MAX_TOKENS: u32 = 32_000;
/// How long one answer may take.
const TIMEOUT: Duration = Duration::from_secs(20 * 60);

/// A conversation with one OpenAI model.
pub(crate) struct OpenAi {
    key: String,
    model: String,
    messages: Vec<Value>,
    agent: ureq::Agent,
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
            agent: http::agent(TIMEOUT),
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
    })
}

/// Reads a response: the reply's text, or an error saying why there is no
/// usable answer.
pub(crate) fn read_response(status: u16, text: &str) -> Result<String> {
    let value = http::parse_json(status, text)?;
    if status != 200 {
        return Err(http::api_error(
            status,
            &value,
            "/error/type",
            "/error/message",
        ));
    }
    let Some(choice) = value.pointer("/choices/0") else {
        return Err(anyhow!("the API answered with no choices"));
    };
    if let Some(refusal) = choice
        .pointer("/message/refusal")
        .and_then(Value::as_str)
        .filter(|refusal| !refusal.is_empty())
    {
        return Err(anyhow!(
            "the model declined (refusal): {}",
            http::bounded(refusal)
        ));
    }
    match choice.get("finish_reason").and_then(Value::as_str) {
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
        Some(_) | None => {}
    }
    let text = choice
        .pointer("/message/content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if text.trim().is_empty() {
        // Kept, the empty turn would be replayed as the assistant's answer.
        return Err(anyhow!(
            "the model answered with no text (finish_reason {})",
            choice
                .get("finish_reason")
                .and_then(Value::as_str)
                .unwrap_or("unstated")
        ));
    }
    Ok(text.to_owned())
}

impl Author for OpenAi {
    fn describe(&self) -> String {
        format!("OpenAI {}", self.model)
    }

    fn start(&mut self, system: &str) {
        self.messages = vec![json!({ "role": "system", "content": system })];
    }

    fn send(&mut self, turn: Vec<Part>) -> Result<String> {
        self.messages
            .push(json!({ "role": "user", "content": content(&turn) }));
        let body = body(&self.model, &self.messages);
        let bearer = format!("Bearer {}", self.key);
        let outcome = http::post_json(
            &self.agent,
            "OpenAI",
            URL,
            &[("authorization", bearer.as_str())],
            &body,
        )
        .and_then(|(status, text)| read_response(status, &text));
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

    #[test]
    fn a_response_gives_its_text() -> Result<()> {
        let text = r#"{"choices":[{"message":{"role":"assistant","content":"Hello"},"finish_reason":"stop"}]}"#;
        let reply = read_response(200, text)?;
        ensure!(reply == "Hello", "text: {reply}");
        Ok(())
    }

    #[test]
    fn errors_refusals_and_truncation_are_errors() -> Result<()> {
        let cases = [
            (
                401,
                r#"{"error":{"type":"invalid_request_error","message":"Incorrect API key"}}"#,
                "invalid_request_error",
            ),
            (
                200,
                r#"{"choices":[{"message":{"content":null,"refusal":"I cannot help"},"finish_reason":"stop"}]}"#,
                "I cannot help",
            ),
            (
                200,
                r#"{"choices":[{"message":{"content":"<file"},"finish_reason":"length"}]}"#,
                "cut off",
            ),
            (
                200,
                r#"{"choices":[{"message":{"content":""},"finish_reason":"content_filter"}]}"#,
                "content filter",
            ),
            (200, r#"{"choices":[]}"#, "no choices"),
            (
                200,
                r#"{"choices":[{"message":{"content":null},"finish_reason":"stop"}]}"#,
                "no text",
            ),
            (502, "<html>bad gateway</html>", "not JSON"),
        ];
        for (status, text, expected) in cases {
            let got = read_response(status, text);
            ensure!(
                got.as_ref()
                    .err()
                    .is_some_and(|e| e.to_string().contains(expected)),
                "{status} {text}: expected an error with {expected:?}, got {got:?}"
            );
        }
        Ok(())
    }
}

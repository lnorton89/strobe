// ============================================================================
// Module:       strobe_forge::google
// Description:  Google's Gemini `generateContent` API as an `Author`: the key
//               from the environment, the skill as the system instruction,
//               the picture inline.
//
// Dependencies: anyhow, serde_json; crate::{author, http}
// ============================================================================

//! Gemini through `POST /v1beta/models/<model>:generateContent` (D600).
//!
//! - **Key**: `GEMINI_API_KEY`, else `GOOGLE_API_KEY`, read once, sent only
//!   as the `x-goog-api-key` header (never in the URL, which an error or a
//!   log could repeat), never logged, never written (BYOK). Unset refuses
//!   before anything runs.
//! - **Request**: the skill as `systemInstruction`, every turn so far
//!   (Gemini calls the assistant `model`), and `maxOutputTokens`. A picture
//!   is an `inline_data` part, so nothing is uploaded.
//! - **Reply**: the text parts joined, thinking parts (`thought: true`)
//!   left out. A blocked prompt, a `SAFETY`-type stop or a `MAX_TOKENS` stop
//!   is an error naming it.
//!
//! **Not run against the real API** (backlog I-07): the shapes follow
//! Google's documentation and are unit-tested with canned bodies only.

use crate::author::{Author, Part};
use crate::http;
use anyhow::{Result, anyhow, ensure};
use serde_json::{Value, json};
use std::time::Duration;

/// The endpoint, before the model.
const BASE: &str = "https://generativelanguage.googleapis.com/v1beta/models/";
/// The variables the key is read from, in order.
const KEY_VARS: [&str; 2] = ["GEMINI_API_KEY", "GOOGLE_API_KEY"];
/// Room for thinking and a whole scene.
const MAX_TOKENS: u32 = 32_000;
/// How long one answer may take.
const TIMEOUT: Duration = Duration::from_secs(20 * 60);

/// A conversation with one Gemini model.
pub(crate) struct Google {
    key: String,
    model: String,
    system: String,
    contents: Vec<Value>,
    agent: ureq::Agent,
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
            agent: http::agent(TIMEOUT),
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

/// Reads a response: the reply's text, or an error saying why there is no
/// usable answer.
pub(crate) fn read_response(status: u16, text: &str) -> Result<String> {
    let value = http::parse_json(status, text)?;
    if status != 200 {
        return Err(http::api_error(
            status,
            &value,
            "/error/status",
            "/error/message",
        ));
    }
    if let Some(reason) = value
        .pointer("/promptFeedback/blockReason")
        .and_then(Value::as_str)
    {
        return Err(anyhow!("the prompt was blocked (blockReason {reason})"));
    }
    let Some(candidate) = value.pointer("/candidates/0") else {
        return Err(anyhow!("the API answered with no candidates"));
    };
    let finish = candidate.get("finishReason").and_then(Value::as_str);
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
        Some(_) | None => {}
    }
    let text = candidate
        .pointer("/content/parts")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter(|part| part.get("thought").and_then(Value::as_bool) != Some(true))
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default();
    if text.trim().is_empty() {
        // Kept, the empty turn would be replayed as the model's answer.
        return Err(anyhow!(
            "the model answered with no text (finishReason {})",
            finish.unwrap_or("unstated")
        ));
    }
    Ok(text)
}

impl Author for Google {
    fn describe(&self) -> String {
        format!("Google {}", self.model)
    }

    fn start(&mut self, system: &str) {
        system.clone_into(&mut self.system);
        self.contents.clear();
    }

    fn send(&mut self, turn: Vec<Part>) -> Result<String> {
        self.contents
            .push(json!({ "role": "user", "parts": parts(&turn) }));
        let body = body(&self.system, &self.contents);
        let url = format!("{BASE}{}:generateContent", self.model);
        let outcome = http::post_json(
            &self.agent,
            "Google",
            &url,
            &[("x-goog-api-key", self.key.as_str())],
            &body,
        )
        .and_then(|(status, text)| read_response(status, &text));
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

    #[test]
    fn a_response_joins_its_text_and_drops_thinking() -> Result<()> {
        let text = r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"hmm","thought":true},{"text":"Hello "},{"text":"there"}]},"finishReason":"STOP"}]}"#;
        let reply = read_response(200, text)?;
        ensure!(reply == "Hello there", "text: {reply}");
        Ok(())
    }

    #[test]
    fn errors_blocks_and_truncation_are_errors() -> Result<()> {
        let cases = [
            (
                400,
                r#"{"error":{"code":400,"message":"API key not valid","status":"INVALID_ARGUMENT"}}"#,
                "INVALID_ARGUMENT",
            ),
            (
                200,
                r#"{"promptFeedback":{"blockReason":"OTHER"},"candidates":[]}"#,
                "blockReason OTHER",
            ),
            (
                200,
                r#"{"candidates":[{"content":{"parts":[]},"finishReason":"SAFETY"}]}"#,
                "SAFETY",
            ),
            (
                200,
                r#"{"candidates":[{"content":{"parts":[{"text":"<file"}]},"finishReason":"MAX_TOKENS"}]}"#,
                "cut off",
            ),
            (200, r#"{"candidates":[]}"#, "no candidates"),
            // No text at all: replaying it as the model's turn would be
            // refused, so it is an error and the user turn is taken back.
            (
                200,
                r#"{"candidates":[{"finishReason":"OTHER"}]}"#,
                "no text",
            ),
            (
                200,
                r#"{"candidates":[{"content":{"parts":[{"text":"hm","thought":true}]},"finishReason":"STOP"}]}"#,
                "no text",
            ),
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
}

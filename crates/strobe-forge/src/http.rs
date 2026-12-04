// ============================================================================
// Module:       strobe_forge::http
// Description:  The one blocking HTTPS POST every provider shares: JSON in,
//               status and body text out, a key only ever in a header.
//
// Dependencies: anyhow, serde_json, ureq
// ============================================================================

//! The transport under every [`crate::author::Author`] (D600).
//!
//! A provider builds its request as a [`serde_json::Value`] and reads the
//! answer with a pure function, so the wire format is tested without a
//! network. This module only moves the bytes: it never sees a URL with a key
//! in it (every provider sends its key as a header) and an error it returns
//! names the provider, not the request.

use anyhow::{Result, anyhow};
use serde_json::Value;
use std::time::Duration;

/// A client that treats a 4xx or 5xx answer as an answer (the provider's
/// error body says why), waits up to `timeout` for one, and names this tool.
pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .user_agent(concat!("strobe-forge/", env!("CARGO_PKG_VERSION")))
        .build();
    ureq::Agent::new_with_config(config)
}

/// Posts `body` as JSON to `url` with `headers`, and returns the status and
/// the body text. `who` names the provider in an error.
pub(crate) fn post_json(
    agent: &ureq::Agent,
    who: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: &Value,
) -> Result<(u16, String)> {
    let mut request = agent.post(url).header("content-type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut response = request
        .send(body.to_string())
        .map_err(|e| anyhow!("could not reach the {who} API: {e}"))?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|e| anyhow!("reading the answer from {who}: {e}"))?;
    Ok((status, text))
}

/// Parses a response body, or says what came back instead of JSON.
pub(crate) fn parse_json(status: u16, text: &str) -> Result<Value> {
    serde_json::from_str(text)
        .map_err(|e| anyhow!("the API answered {status} with something that is not JSON: {e}"))
}

/// A provider's error body as one sentence: the strings at the two JSON
/// pointers, with fallbacks when the body does not have them.
pub(crate) fn api_error(status: u16, value: &Value, kind: &str, message: &str) -> anyhow::Error {
    let kind = value
        .pointer(kind)
        .and_then(Value::as_str)
        .unwrap_or("error");
    let message = value
        .pointer(message)
        .and_then(Value::as_str)
        .unwrap_or("no message");
    anyhow!(
        "the API refused the request ({status} {}): {}",
        bounded(kind),
        bounded(message)
    )
}

/// `text` cut to a length a log line and a terminal can carry: a provider's
/// message is its own, and ureq lets a body run to 10 MB.
pub(crate) fn bounded(text: &str) -> String {
    const MOST: usize = 500;
    match text.char_indices().nth(MOST) {
        Some((at, _)) => format!("{}… ({} bytes in all)", &text[..at], text.len()),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, ensure};
    use serde_json::json;

    #[test]
    fn a_provider_error_message_is_bounded() -> Result<()> {
        let huge = "é".repeat(100_000);
        let value = json!({ "error": { "type": huge, "message": huge } });
        let error = api_error(500, &value, "/error/type", "/error/message").to_string();
        ensure!(
            error.len() < 3_000,
            "the error carries {} bytes of the provider's text",
            error.len()
        );
        let short = api_error(
            401,
            &json!({ "error": { "message": "bad key" } }),
            "/t",
            "/error/message",
        );
        ensure!(short.to_string().ends_with("bad key"), "{short}");
        Ok(())
    }
}

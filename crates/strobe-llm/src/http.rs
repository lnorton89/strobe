// ============================================================================
// Module:       strobe_llm::http
// Description:  What the providers share around the stream: the HTTP client,
//               error bodies as one sentence, bounded text.
//
// Dependencies: serde_json, ureq; crate::{error, stream}
// ============================================================================

//! The shared pieces under every client (D600, D864).
//!
//! A provider builds its request as a [`serde_json::Value`] and reads the
//! streamed answer with a pure accumulator, so the wire format is tested
//! without a network ([`crate::stream`] moves the bytes). Every provider sends
//! its key as a header, and an error names the provider, not the request.

use crate::error::Error;
use serde_json::Value;

/// A client that treats a 4xx or 5xx answer as an answer (the provider's
/// error body says why), and names this tool. It carries no whole-request
/// timeout: a stream's deadlines are [`crate::stream::run`]'s (an idle one
/// and an overall one). The client's own timeouts only bound the phases it
/// can see: the wait for the response head (the idle limit) and the body (the
/// overall cap, so a reader thread abandoned by a stall still ends).
///
/// It follows no redirect (D1195): ureq drops only `authorization` and
/// `cookie` on the way to another host, so a 301, 302 or 303 would hand the
/// `x-api-key` or `x-goog-api-key` header to wherever it pointed. No provider
/// redirects these endpoints, so a 3xx is an answer like any other refusal.
///
/// Plain `http` to this machine goes through no proxy: ureq takes one from
/// `HTTP_PROXY` or `ALL_PROXY` for `localhost` too unless `NO_PROXY` says
/// not, which would carry the key off the machine in clear text.
pub(crate) fn agent(limits: crate::stream::Limits, url: &str) -> ureq::Agent {
    let mut config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(std::time::Duration::from_secs(30)))
        .timeout_recv_response(Some(limits.idle))
        .timeout_recv_body(Some(limits.total))
        .user_agent(concat!("strobe-llm/", env!("CARGO_PKG_VERSION")));
    if url.starts_with("http://") && crate::provider::is_loopback(url) {
        config = config.proxy(None);
    }
    ureq::Agent::new_with_config(config.build())
}

/// The error for a non-200 answer: the provider's own error body as one
/// sentence, or what came back instead of JSON.
pub(crate) fn error_from_body(status: u16, text: &str, kind: &str, message: &str) -> Error {
    match parse_json(status, text) {
        Ok(value) => api_error(status, &value, kind, message),
        Err(error) => error,
    }
}

/// The variant an HTTP status means.
fn by_status(status: u16, text: String) -> Error {
    match status {
        401 | 403 => Error::Auth(text),
        429 | 529 => Error::RateLimited(text),
        _ => Error::Other(text),
    }
}

/// Parses a response body, or says what came back instead of JSON.
pub(crate) fn parse_json(status: u16, text: &str) -> Result<Value, Error> {
    serde_json::from_str(text).map_err(|e| {
        by_status(
            status,
            format!(
                "the API answered {status} with something that is not JSON ({e}): {}",
                bounded(text.trim())
            ),
        )
    })
}

/// A provider's error body as one sentence: the strings at the two JSON
/// pointers, with fallbacks when the body does not have them. Some
/// compatible servers send `error` as a bare string.
pub(crate) fn api_error(status: u16, value: &Value, kind: &str, message: &str) -> Error {
    let kind = value
        .pointer(kind)
        .and_then(Value::as_str)
        .unwrap_or("error");
    let message = value
        .pointer(message)
        .or_else(|| value.get("error"))
        .and_then(Value::as_str)
        .unwrap_or("no message");
    by_status(
        status,
        format!(
            "the API refused the request ({status} {}): {}",
            bounded(kind),
            bounded(message)
        ),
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
    fn plain_http_to_this_machine_takes_no_proxy() -> Result<()> {
        let agent = agent(crate::stream::LIMITS, "http://127.0.0.1:1/v1");
        ensure!(
            agent.config().proxy().is_none(),
            "a proxy would see the key"
        );
        Ok(())
    }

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
        ensure!(matches!(short, Error::Auth(_)), "401 is auth: {short:?}");
        Ok(())
    }

    #[test]
    fn a_status_names_the_kind_of_failure_and_a_string_error_is_read() -> Result<()> {
        let body = json!({ "error": "model not found" });
        let got = api_error(404, &body, "/error/type", "/error/message");
        ensure!(
            matches!(got, Error::Other(_)) && got.to_string().ends_with("model not found"),
            "{got:?}"
        );
        for (status, limited) in [(429, true), (529, true), (503, false)] {
            let got = api_error(status, &body, "/t", "/m");
            ensure!(
                matches!(got, Error::RateLimited(_)) == limited,
                "{status}: {got:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_body_that_is_not_json_keeps_its_status_and_text() -> Result<()> {
        let error = error_from_body(
            503,
            "<html>upstream down</html>",
            "/error/type",
            "/error/message",
        )
        .to_string();
        ensure!(error.contains("503"), "the status is lost: {error}");
        ensure!(
            error.contains("<html>upstream down</html>"),
            "the body text is lost: {error}"
        );
        Ok(())
    }
}

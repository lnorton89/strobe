// ============================================================================
// Module:       strobe_llm::models
// Description:  Which models a key or a server offers, for a picker.
//
// Dependencies: serde_json, ureq; crate::{anthropic, cancel, error, http,
//               key, provider, stream}
// ============================================================================

//! `GET` of each provider's model list: Anthropic and Google page theirs, the
//! Chat Completions servers answer `data[].id` in one go. Nothing here is
//! billed, so there is no retry and no usage.

use crate::anthropic;
use crate::cancel::CancelToken;
use crate::error::Error;
use crate::http;
use crate::key::ApiKey;
use crate::provider::{self, Provider};
use crate::stream::{self, Limits};
use serde_json::Value;
use std::time::Duration;

/// The most pages read, so a server that always names a next one ends.
const MOST_PAGES: usize = 20;

/// A list is small and quick.
const LIMITS: Limits = Limits {
    idle: Duration::from_secs(30),
    total: Duration::from_secs(60),
    ..stream::LIMITS
};

/// The ids of the models `provider` offers to `key` that a chat can use, as
/// the provider orders them. `base_url` is another address than the
/// provider's own.
pub fn list_models(
    provider: Provider,
    key: Option<&ApiKey>,
    base_url: Option<&str>,
    cancel: &CancelToken,
) -> Result<Vec<String>, Error> {
    if key.is_none() && provider.needs_key() {
        return Err(provider::no_key(provider));
    }
    let base = provider::base_url(provider, base_url, key.is_some())?;
    pages(provider, key, &base, cancel).map_err(|error| error.redacted(key))
}

/// Where the next page starts.
type Cursor = (&'static str, String);

fn pages(
    provider: Provider,
    key: Option<&ApiKey>,
    base: &str,
    cancel: &CancelToken,
) -> Result<Vec<String>, Error> {
    let url = match provider {
        Provider::Anthropic => format!("{base}/v1/models?limit=1000"),
        Provider::Google => format!("{base}/models?pageSize=1000"),
        Provider::OpenAi | Provider::OpenRouter | Provider::Ollama | Provider::Custom => {
            format!("{base}/models")
        }
    };
    let mut headers: Vec<(&'static str, String)> = Vec::new();
    if let Some(key) = key {
        match provider {
            Provider::Anthropic => {
                headers.push(("x-api-key", key.expose().to_owned()));
            }
            Provider::Google => headers.push(("x-goog-api-key", key.expose().to_owned())),
            Provider::OpenAi | Provider::OpenRouter | Provider::Ollama | Provider::Custom => {
                headers.push(("authorization", format!("Bearer {}", key.expose())));
            }
        }
    }
    if provider == Provider::Anthropic {
        headers.push(("anthropic-version", anthropic::VERSION.to_owned()));
    }
    let mut ids = Vec::new();
    let mut cursor: Option<Cursor> = None;
    for _ in 0..MOST_PAGES {
        let value = get(provider, &url, &headers, cursor.take(), cancel)?;
        cursor = read_page(provider, &value, &mut ids)?;
        if cursor.is_none() {
            break;
        }
    }
    Ok(ids)
}

/// One `GET`, its JSON.
fn get(
    provider: Provider,
    url: &str,
    headers: &[(&'static str, String)],
    cursor: Option<Cursor>,
    cancel: &CancelToken,
) -> Result<Value, Error> {
    let mut request = http::agent(LIMITS, url).get(url);
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    if let Some((name, value)) = cursor {
        request = request.query(name, value);
    }
    let who = provider.label();
    let (status, text) = stream::off_thread(cancel, move || {
        request.call().and_then(|mut response| {
            let status = response.status().as_u16();
            response
                .body_mut()
                .read_to_string()
                .map(|text| (status, text))
        })
    })?
    .map_err(|e| Error::Network(format!("no model list from the {who} API: {e}")))?;
    if status == 200 {
        return http::parse_json(status, &text);
    }
    let kind = match provider {
        Provider::Google => "/error/status",
        Provider::Anthropic
        | Provider::OpenAi
        | Provider::OpenRouter
        | Provider::Ollama
        | Provider::Custom => "/error/type",
    };
    let error = http::error_from_body(status, &text, kind, "/error/message");
    if status == 400 && text.contains("API_KEY_INVALID") {
        return Err(Error::Auth(error.to_string()));
    }
    Err(error)
}

/// Adds a page's chat models to `ids`; where the next page starts.
fn read_page(
    provider: Provider,
    value: &Value,
    ids: &mut Vec<String>,
) -> Result<Option<Cursor>, Error> {
    let field = match provider {
        Provider::Google => "models",
        Provider::Anthropic
        | Provider::OpenAi
        | Provider::OpenRouter
        | Provider::Ollama
        | Provider::Custom => "data",
    };
    // Some compatible servers answer `"data": null` with no model installed.
    let list = match value.get(field) {
        Some(Value::Array(list)) => list.as_slice(),
        Some(Value::Null) => &[],
        None if provider == Provider::Google => &[],
        Some(_) | None => {
            return Err(Error::Other(format!(
                "the {} model list has no `{field}` array",
                provider.label()
            )));
        }
    };
    let text = |model: &Value, key: &str| model.get(key).and_then(Value::as_str).map(str::to_owned);
    for model in list {
        let id = match provider {
            Provider::Google => {
                let generates = model
                    .get("supportedGenerationMethods")
                    .and_then(Value::as_array)
                    .is_some_and(|methods| methods.iter().any(|m| m == "generateContent"));
                text(model, "name")
                    .filter(|_| generates)
                    .map(|name| name.strip_prefix("models/").unwrap_or(&name).to_owned())
            }
            Provider::OpenAi => text(model, "id").filter(|id| openai_chats(id)),
            Provider::Anthropic | Provider::OpenRouter | Provider::Ollama | Provider::Custom => {
                text(model, "id")
            }
        };
        ids.extend(id);
    }
    Ok(match provider {
        Provider::Anthropic => {
            let more = value.get("has_more").and_then(Value::as_bool) == Some(true);
            text(value, "last_id")
                .filter(|_| more)
                .map(|id| ("after_id", id))
        }
        Provider::Google => text(value, "nextPageToken")
            .filter(|token| !token.is_empty())
            .map(|token| ("pageToken", token)),
        Provider::OpenAi | Provider::OpenRouter | Provider::Ollama | Provider::Custom => None,
    })
}

/// Whether OpenAI's model `id` is one Chat Completions can hold this kind of
/// chat with: its list also carries audio, image and embedding models.
fn openai_chats(id: &str) -> bool {
    let family = id.starts_with("gpt-")
        || id
            .strip_prefix('o')
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    family
        && ![
            "audio",
            "realtime",
            "transcribe",
            "tts",
            "image",
            "search",
            "instruct",
            "codex",
            "embedding",
        ]
        .iter()
        .any(|other| id.contains(other))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, ensure};
    use serde_json::json;

    #[test]
    fn openai_lists_only_its_chat_models() -> Result<()> {
        let value = json!({ "data": [
            { "id": "gpt-5" }, { "id": "o3-mini" }, { "id": "gpt-4o-audio-preview" },
            { "id": "text-embedding-3-small" }, { "id": "omni-moderation-latest" },
        ] });
        let mut ids = Vec::new();
        let next = read_page(Provider::OpenAi, &value, &mut ids)?;
        ensure!(ids == ["gpt-5", "o3-mini"] && next.is_none(), "{ids:?}");
        Ok(())
    }

    #[test]
    fn a_page_names_the_next_one_and_a_wrong_shape_is_an_error() -> Result<()> {
        let mut ids = Vec::new();
        let google = json!({ "models": [
            { "name": "models/gemini-2.5-pro", "supportedGenerationMethods": ["generateContent"] },
            { "name": "models/embed", "supportedGenerationMethods": ["embedContent"] },
        ], "nextPageToken": "abc" });
        let next = read_page(Provider::Google, &google, &mut ids)?;
        ensure!(ids == ["gemini-2.5-pro"], "{ids:?}");
        ensure!(next == Some(("pageToken", "abc".to_owned())), "{next:?}");
        let claude = json!({ "data": [{ "id": "c1" }], "has_more": false, "last_id": "c1" });
        ensure!(
            read_page(Provider::Anthropic, &claude, &mut ids)?.is_none(),
            "the last page"
        );
        let wrong = read_page(Provider::Custom, &json!({ "models": [] }), &mut ids);
        ensure!(wrong.is_err(), "{wrong:?}");
        Ok(())
    }
}

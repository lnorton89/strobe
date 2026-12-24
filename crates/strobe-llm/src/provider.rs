// ============================================================================
// Module:       strobe_llm::provider
// Description:  The providers, the presets on the OpenAI-compatible client,
//               their base URLs and what a connection is made from.
//
// Dependencies: crate::{error, key}
// ============================================================================

//! Who answers (D600, D1286).
//!
//! Three wire formats: Anthropic's Messages API, Google's `generateContent`
//! and OpenAI's Chat Completions. The last also serves OpenRouter, a local
//! Ollama and any other server that speaks it.

#[cfg(any(feature = "net", test))]
use crate::error::Error;
use crate::key::ApiKey;
#[cfg(any(feature = "net", test))]
use std::net::{Ipv4Addr, Ipv6Addr};

/// Which service, and so which wire format and defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// Claude, the Messages API.
    Anthropic,
    /// GPT, Chat Completions.
    OpenAi,
    /// Gemini, `generateContent`.
    Google,
    /// OpenRouter, Chat Completions.
    OpenRouter,
    /// A local Ollama, Chat Completions, no key.
    Ollama,
    /// Any other server that speaks Chat Completions; needs a base URL.
    Custom,
}

impl Provider {
    /// Every provider, in the order a picker lists them.
    pub const ALL: [Self; 6] = [
        Self::Anthropic,
        Self::OpenAi,
        Self::Google,
        Self::OpenRouter,
        Self::Ollama,
        Self::Custom,
    ];

    /// Its name for a person.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic",
            Self::OpenAi => "OpenAI",
            Self::Google => "Google",
            Self::OpenRouter => "OpenRouter",
            Self::Ollama => "Ollama",
            Self::Custom => "custom server",
        }
    }

    /// Where it is, unless told otherwise; `None` for [`Self::Custom`].
    #[must_use]
    pub const fn default_base_url(self) -> Option<&'static str> {
        match self {
            Self::Anthropic => Some("https://api.anthropic.com"),
            Self::OpenAi => Some("https://api.openai.com/v1"),
            Self::Google => Some("https://generativelanguage.googleapis.com/v1beta"),
            Self::OpenRouter => Some("https://openrouter.ai/api/v1"),
            Self::Ollama => Some("http://localhost:11434/v1"),
            Self::Custom => None,
        }
    }

    /// The model to start with; `None` where what exists depends on the
    /// account or the machine (ask `list_models`).
    #[must_use]
    pub const fn default_model(self) -> Option<&'static str> {
        match self {
            Self::Anthropic => Some("claude-opus-5-5"),
            Self::OpenAi => Some("gpt-5"),
            Self::Google => Some("gemini-2.5-pro"),
            Self::OpenRouter | Self::Ollama | Self::Custom => None,
        }
    }

    /// Whether it cannot be used without a key.
    #[must_use]
    pub const fn needs_key(self) -> bool {
        match self {
            Self::Anthropic | Self::OpenAi | Self::Google | Self::OpenRouter => true,
            Self::Ollama | Self::Custom => false,
        }
    }
}

/// What a connection is made from. All values: this crate reads no
/// environment.
#[derive(Debug, Clone)]
pub struct Config {
    /// Who answers.
    pub provider: Provider,
    /// The key; `None` where [`Provider::needs_key`] is false.
    pub key: Option<ApiKey>,
    /// The model id, as the provider names it.
    pub model: String,
    /// Another base URL than the provider's default.
    pub base_url: Option<String>,
    /// The most tokens one answer may take, thinking included where the
    /// provider counts it; `None` for the client's default.
    pub max_tokens: Option<u32>,
}

/// The key, or an error saying `provider` needs one.
#[cfg(feature = "net")]
pub(crate) fn required(provider: Provider, key: Option<ApiKey>) -> Result<ApiKey, Error> {
    key.ok_or_else(|| no_key(provider))
}

/// The error for a provider that was given no key.
#[cfg(feature = "net")]
pub(crate) fn no_key(provider: Provider) -> Error {
    Error::Auth(format!("{} needs an API key", provider.label()))
}

/// `model` trimmed, refused when nothing is left.
#[cfg(feature = "net")]
pub(crate) fn model_name(model: &str) -> Result<&str, Error> {
    let model = model.trim();
    if model.is_empty() {
        return Err(Error::Other("no model was named".to_owned()));
    }
    Ok(model)
}

/// `given` as a token budget: zero buys no answer, so it is refused.
#[cfg(feature = "net")]
pub(crate) fn budget(given: Option<u32>) -> Result<Option<u32>, Error> {
    if given == Some(0) {
        return Err(Error::Other(
            "the answer's token budget must be at least 1".to_owned(),
        ));
    }
    Ok(given)
}

/// Whether the host of `url` is this machine: `localhost`, a name ending in
/// `.localhost`, `127.0.0.0/8` or `[::1]`. Anything it cannot read for sure
/// is not.
#[cfg(any(feature = "net", test))]
pub(crate) fn is_loopback(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or_default();
    let digits = |port: &str| port.chars().all(|c| c.is_ascii_digit());
    if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((host, after)) = bracketed.split_once(']') else {
            return false;
        };
        return (after.is_empty() || after.strip_prefix(':').is_some_and(digits))
            && host.parse::<Ipv6Addr>().is_ok_and(|ip| ip.is_loopback());
    }
    let (host, port) = authority.split_once(':').unwrap_or((authority, ""));
    let host = host.to_ascii_lowercase();
    let name = host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    digits(port)
        && name
        && (host == "localhost"
            || host.ends_with(".localhost")
            || host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback()))
}

/// The base URL to use: `given`, else the provider's default, without a
/// trailing slash. It must be plain `http(s)://host[:port][/path]`: no user
/// name or password, query or fragment, any of which could carry a secret
/// into an error message. With a key (`keyed`), plain `http` is for this
/// machine only: to anywhere else it would send the key in clear text.
#[cfg(any(feature = "net", test))]
pub(crate) fn base_url(
    provider: Provider,
    given: Option<&str>,
    keyed: bool,
) -> Result<String, Error> {
    let given = given.map(str::trim).filter(|url| !url.is_empty());
    let Some(url) = given.or(provider.default_base_url()) else {
        return Err(Error::Other(format!(
            "the {} needs a base URL",
            provider.label()
        )));
    };
    let url = url.trim_end_matches('/');
    let host = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    let plain = host.is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
        && !url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '@' | '?' | '#'));
    if !plain {
        return Err(Error::Other(format!(
            "the {} base URL must look like http://host:port/path, with no password or query",
            provider.label()
        )));
    }
    if keyed && url.starts_with("http://") && !is_loopback(url) {
        return Err(Error::Insecure(format!(
            "the {} base URL is plain http to another machine, which would send your API key \
             unencrypted: use https, or remove the key if the server needs none",
            provider.label()
        )));
    }
    Ok(url.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, ensure};

    #[test]
    fn every_preset_has_a_base_url_and_custom_asks_for_one() -> Result<()> {
        for provider in Provider::ALL {
            let got = base_url(provider, None, false);
            ensure!(
                got.is_ok() == (provider != Provider::Custom),
                "{provider:?}: {got:?}"
            );
        }
        ensure!(
            base_url(Provider::Custom, Some(" http://10.0.0.2:8000/v1/ "), false)?
                == "http://10.0.0.2:8000/v1",
            "trimmed"
        );
        Ok(())
    }

    #[test]
    fn a_key_is_not_sent_to_another_machine_in_clear_text() -> Result<()> {
        for remote in [
            "http://10.0.0.2:8000/v1",
            "http://llm.example.com/v1",
            "http://localhost.example.com",
            "http://127.0.0.1.example.com",
            "http://notlocalhost:1",
            "http://[2001:db8::1]:80/v1",
            "http://[::1].example.com",
            "http://localhost:80.example.com",
            "http://evil.example\\.localhost",
            "http://0.0.0.0:8000",
        ] {
            let got = base_url(Provider::Custom, Some(remote), true);
            ensure!(matches!(got, Err(Error::Insecure(_))), "{remote}: {got:?}");
            let without = base_url(Provider::Custom, Some(remote), false);
            ensure!(without.is_ok(), "{remote} with no key: {without:?}");
        }
        for local in [
            "http://localhost:11434/v1",
            "http://LocalHost",
            "http://ollama.localhost:80/v1",
            "http://127.0.0.1:8000",
            "http://127.8.9.10/v1",
            "http://[::1]:8000/v1",
            "http://[::1]",
        ] {
            let got = base_url(Provider::Custom, Some(local), true);
            ensure!(got.is_ok(), "{local} is this machine: {got:?}");
        }
        for secure in ["https://llm.example.com/v1", "https://10.0.0.2:8000"] {
            for keyed in [true, false] {
                let got = base_url(Provider::Custom, Some(secure), keyed);
                ensure!(got.is_ok(), "{secure}: {got:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn a_base_url_that_could_hide_a_secret_is_refused_without_being_repeated() -> Result<()> {
        for bad in [
            "ftp://host",
            "host:1",
            "https://",
            "https://user:hunter2@host",
            "https://host/v1?key=hunter2",
            "https://host/#hunter2",
        ] {
            let got = base_url(Provider::Custom, Some(bad), false);
            let Err(error) = got else {
                anyhow::bail!("{bad} was accepted");
            };
            ensure!(!error.to_string().contains("hunter2"), "{error}");
        }
        Ok(())
    }
}

// ============================================================================
// Module:       strobe_forge::author
// Description:  Who `make` talks to: the `--provider` values, their keys
//               from the environment, and what a turn prints while it runs.
//
// Dependencies: anyhow, clap; strobe-llm (the clients, behind the `llm`
//               feature)
// ============================================================================

//! The model boundary, forge side. The [`Author`] trait and the clients are
//! `strobe-llm`'s (D1284); this module keeps what is the command line's: the
//! `--provider` choice, the key variables, and the lines on stderr.
//!
//! The tests use a fake with canned replies, so no test needs a key or the
//! network.

use anyhow::{Result, anyhow};
use std::time::{Duration, Instant};
pub(crate) use strobe_llm::{Author, CancelToken, Part, Update, Usage};

/// Who answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Provider {
    /// Claude, the Messages API (`ANTHROPIC_API_KEY`).
    Anthropic,
    /// GPT, the Chat Completions API (`OPENAI_API_KEY`).
    Openai,
    /// Gemini, `generateContent` (`GEMINI_API_KEY` or `GOOGLE_API_KEY`).
    Google,
}

impl Provider {
    /// The library's name for it.
    const fn client(self) -> strobe_llm::Provider {
        match self {
            Self::Anthropic => strobe_llm::Provider::Anthropic,
            Self::Openai => strobe_llm::Provider::OpenAi,
            Self::Google => strobe_llm::Provider::Google,
        }
    }

    /// The model used unless `--model` says otherwise; empty only if the
    /// library had none, which its connection refuses.
    fn default_model(self) -> &'static str {
        self.client().default_model().unwrap_or_default()
    }

    /// The variables its key is read from, in order.
    #[cfg(feature = "llm")]
    const fn key_vars(self) -> &'static [&'static str] {
        match self {
            Self::Anthropic => &["ANTHROPIC_API_KEY"],
            Self::Openai => &["OPENAI_API_KEY"],
            Self::Google => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        }
    }
}

/// The author for `provider` and `model` (the provider's default when
/// `None`), its key from the provider's environment variable. Unset refuses
/// before anything runs.
#[cfg(feature = "llm")]
pub(crate) fn from_env(provider: Provider, model: Option<&str>) -> Result<Box<dyn Author>> {
    let key = provider
        .key_vars()
        .iter()
        .find_map(|var| strobe_llm::ApiKey::new(&std::env::var(var).unwrap_or_default()));
    let Some(key) = key else {
        return Err(anyhow!(match provider.key_vars() {
            [first, second] => format!(
                "neither {first} nor {second} is set: `make` sends the picture to {} with your \
                 own key (bring your own key); set one in the environment and run again",
                provider.client().label()
            ),
            vars => format!(
                "{} is not set: `make` sends the picture to {} with your own key (bring your own \
                 key); set it in the environment and run again",
                vars.join(", "),
                provider.client().label()
            ),
        }));
    };
    Ok(strobe_llm::connect(strobe_llm::Config {
        provider: provider.client(),
        key: Some(key),
        model: model.unwrap_or(provider.default_model()).to_owned(),
        base_url: None,
        max_tokens: None,
    })?)
}

/// Without the `llm` feature there is no HTTP client, so no author.
#[cfg(not(feature = "llm"))]
pub(crate) fn from_env(provider: Provider, model: Option<&str>) -> Result<Box<dyn Author>> {
    let model = model.unwrap_or(provider.default_model());
    Err(anyhow!(
        "strobe-forge was built without the `llm` feature, so `make` cannot reach {model}; \
         build it with default features"
    ))
}

/// What a turn prints, on stderr beside the loop's other notes: each retry,
/// and how much has arrived, at most every few seconds, so a long answer
/// shows life.
pub(crate) fn printer() -> impl FnMut(Update<'_>) {
    const EVERY: Duration = Duration::from_secs(5);
    let started = Instant::now();
    let mut last: Option<Instant> = None;
    move |update| match update {
        Update::Text(_) => {}
        Update::Progress { who, chars } => {
            let now = Instant::now();
            if last.is_none_or(|last| now.duration_since(last) >= EVERY) {
                last = Some(now);
                eprintln!(
                    "  {who}: writing... {chars} chars so far ({} s)",
                    started.elapsed().as_secs()
                );
            }
        }
        Update::Retry {
            who,
            why,
            wait,
            retry,
            of,
        } => eprintln!(
            "  {who}: {why}; trying again in {} s (retry {retry} of {of})",
            wait.as_secs_f32()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::ensure;

    #[test]
    fn every_provider_has_a_default_model() -> Result<()> {
        for provider in [Provider::Anthropic, Provider::Openai, Provider::Google] {
            ensure!(
                !provider.default_model().is_empty(),
                "{provider:?} has no default model"
            );
        }
        Ok(())
    }
}

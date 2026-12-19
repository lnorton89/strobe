// ============================================================================
// Module:       strobe_forge::author
// Description:  The provider-neutral boundary `make` talks to a model
//               through: a conversation of text and image parts in, the
//               model's text out.
//
// Dependencies: anyhow, clap; crate::{anthropic, openai, google} (behind the
//               `llm` feature)
// ============================================================================

//! The model boundary (`docs/LLM_SHADER_CREATION.md`, "Provider-neutral
//! boundary").
//!
//! An [`Author`] holds one conversation. The loop gives it the system
//! prompt once, then sends turns of [`Part`]s and gets the reply's text
//! back. The provider keeps its own transcript in its own shape (the
//! Anthropic one replays its replies' content blocks unchanged), so nothing
//! here knows a provider's wire format. No tools are offered: the reply is
//! text and [`crate::reply`] parses it.
//!
//! Three real implementations exist, behind the default `llm` feature: the
//! Anthropic Messages API ([`crate::anthropic`]), OpenAI's Chat Completions
//! ([`crate::openai`]) and Google's `generateContent` ([`crate::google`]),
//! picked by [`Provider`] (D600). The tests use a fake with canned replies
//! and each provider's request and response shapes with canned bodies, so
//! no test needs a key or the network.

use anyhow::Result;

/// One piece of a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Part {
    /// Text.
    Text(String),
    /// An encoded image.
    Image {
        /// `image/jpeg` or `image/png`.
        media_type: String,
        /// The bytes, base64.
        base64: String,
    },
}

/// Tokens a run has been billed for (I-16).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    /// Tokens sent, the picture, the skill and the history replayed included.
    pub(crate) input: u64,
    /// Tokens answered, thinking included where the provider counts it.
    pub(crate) output: u64,
}

impl Usage {
    /// Both kinds together, what the token stop counts.
    pub(crate) const fn total(self) -> u64 {
        self.input.saturating_add(self.output)
    }

    /// `self` plus `other`. The providers add each answer's count; without
    /// them only the tests do.
    #[cfg(any(feature = "llm", test))]
    pub(crate) const fn plus(self, other: Self) -> Self {
        Self {
            input: self.input.saturating_add(other.input),
            output: self.output.saturating_add(other.output),
        }
    }
}

/// A model to write scenes with.
pub(crate) trait Author {
    /// What the conversation has used so far, from the provider's own
    /// counts; zero where it gave none.
    fn usage(&self) -> Usage;
    /// Provider and model, for the log (never a key).
    fn describe(&self) -> String;
    /// Starts a conversation with `system` as its system prompt, dropping
    /// any earlier one.
    fn start(&mut self, system: &str);
    /// Sends one user turn and returns the reply's text.
    fn send(&mut self, turn: Vec<Part>) -> Result<String>;
}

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
    /// The model used unless `--model` says otherwise.
    pub(crate) const fn default_model(self) -> &'static str {
        match self {
            Self::Anthropic => "claude-opus-5-5",
            Self::Openai => "gpt-5",
            Self::Google => "gemini-2.5-pro",
        }
    }
}

/// The author for `provider` and `model` (the provider's default when
/// `None`), its key from the provider's environment variable.
#[cfg(feature = "llm")]
pub(crate) fn from_env(provider: Provider, model: Option<&str>) -> Result<Box<dyn Author>> {
    let model = model.unwrap_or(provider.default_model());
    Ok(match provider {
        Provider::Anthropic => Box::new(crate::anthropic::Anthropic::from_env(model)?),
        Provider::Openai => Box::new(crate::openai::OpenAi::from_env(model)?),
        Provider::Google => Box::new(crate::google::Google::from_env(model)?),
    })
}

/// Without the `llm` feature there is no HTTP client, so no author.
#[cfg(not(feature = "llm"))]
pub(crate) fn from_env(provider: Provider, model: Option<&str>) -> Result<Box<dyn Author>> {
    let model = model.unwrap_or(provider.default_model());
    Err(anyhow::anyhow!(
        "strobe-forge was built without the `llm` feature, so `make` cannot reach {model}; \
         build it with default features"
    ))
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

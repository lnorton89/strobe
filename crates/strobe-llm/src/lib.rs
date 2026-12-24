// ============================================================================
// Module:       strobe_llm (library crate root)
// Description:  Streaming clients for LLM providers: which providers there
//               are, how to connect to one, and what the public types are.
//
// Dependencies: thiserror; the modules below (the HTTP ones behind the `net`
//               feature: ureq, serde_json)
// ============================================================================

//! The provider clients that `strobe-forge` and the app share (D1284).
//!
//! An [`Author`] holds one conversation with one model. A turn is
//! [`Part`]s; the answer streams back as [`Update`]s and ends as its whole
//! text or a typed [`Error`], and a [`CancelToken`] stops it (D1285).
//! [`connect`] makes one from a [`Config`]: the [`Provider`], a key, a model
//! and, where wanted, another base URL (D1286). Nothing here reads the
//! environment or prints: the caller brings the values and shows the updates.
//!
//! Without the default `net` feature there is no HTTP client, so only the
//! types and the trait are built.

#[cfg(feature = "net")]
pub mod anthropic;
mod author;
mod cancel;
mod error;
#[cfg(feature = "net")]
pub mod google;
#[cfg(feature = "net")]
mod http;
mod key;
#[cfg(feature = "net")]
mod models;
#[cfg(feature = "net")]
pub mod openai;
mod provider;
#[cfg(feature = "net")]
mod stream;

pub use author::{Author, Part, Update, Usage};
pub use cancel::CancelToken;
pub use error::Error;
pub use key::ApiKey;
#[cfg(feature = "net")]
pub use models::list_models;
pub use provider::{Config, Provider};

/// A conversation with `config`'s provider and model. A missing key, an empty
/// model or a base URL that is not one is refused here, before anything is
/// sent.
#[cfg(feature = "net")]
pub fn connect(config: Config) -> Result<Box<dyn Author>, Error> {
    let Config {
        provider,
        key,
        model,
        base_url,
        max_tokens,
    } = config;
    let base = base_url.as_deref();
    Ok(match provider {
        Provider::Anthropic => Box::new(
            anthropic::Anthropic::new(provider::required(provider, key)?, &model, base)?
                .with_max_tokens(max_tokens)?,
        ),
        Provider::Google => Box::new(
            google::Google::new(provider::required(provider, key)?, &model, base)?
                .with_max_tokens(max_tokens)?,
        ),
        Provider::OpenAi | Provider::OpenRouter | Provider::Ollama | Provider::Custom => {
            Box::new(openai::OpenAi::new(provider, key, &model, base)?.with_max_tokens(max_tokens)?)
        }
    })
}

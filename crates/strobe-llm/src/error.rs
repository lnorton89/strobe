// ============================================================================
// Module:       strobe_llm::error
// Description:  Why a turn or a request failed, by what a person can do about
//               it, each with one sentence to show.
//
// Dependencies: thiserror
// ============================================================================

//! The typed error at the crate's boundary (D1285). The text of every variant
//! is a whole sentence for a person; it never holds a key.

/// Why there is no answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// No key, or the provider refused it.
    #[error("{0}")]
    Auth(String),
    /// The key would cross the network unencrypted, so nothing was sent.
    #[error("{0}")]
    Insecure(String),
    /// Too many requests, or the provider is overloaded.
    #[error("{0}")]
    RateLimited(String),
    /// The model or the provider declined to answer.
    #[error("{0}")]
    Refused(String),
    /// The answer was cut off, so it is not used.
    #[error("{0}")]
    Truncated(String),
    /// The provider could not be reached, or the connection broke or stalled.
    #[error("{0}")]
    Network(String),
    /// The caller cancelled. The provider may have billed the request.
    #[error("the request was cancelled")]
    Cancelled,
    /// Anything else.
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// The sentence, to change it.
    #[cfg(feature = "net")]
    fn text_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Auth(text)
            | Self::Insecure(text)
            | Self::RateLimited(text)
            | Self::Refused(text)
            | Self::Truncated(text)
            | Self::Network(text)
            | Self::Other(text) => Some(text),
            Self::Cancelled => None,
        }
    }

    /// With `; note` after the sentence.
    #[cfg(feature = "net")]
    pub(crate) fn with_note(mut self, note: &str) -> Self {
        if let Some(text) = self.text_mut() {
            text.push_str("; ");
            text.push_str(note);
        }
        self
    }

    /// With `key` removed, should a provider's own message repeat it.
    #[cfg(feature = "net")]
    pub(crate) fn redacted(mut self, key: Option<&crate::key::ApiKey>) -> Self {
        if let (Some(key), Some(text)) = (key, self.text_mut())
            && text.contains(key.expose())
        {
            *text = text.replace(key.expose(), "[key]");
        }
        self
    }
}

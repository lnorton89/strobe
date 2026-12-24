// ============================================================================
// Module:       strobe_llm::key
// Description:  An API key that cannot be printed by accident.
//
// Dependencies: std::fmt
// ============================================================================

//! The person's own key (BYOK). Its `Debug` shows nothing of it, it has no
//! `Display`, and the text itself is visible to this crate only, which sends
//! it as a request header and nowhere else.

use std::fmt;

/// A provider key.
#[derive(Clone)]
pub struct ApiKey(
    #[cfg_attr(
        not(feature = "net"),
        expect(dead_code, reason = "only the HTTP clients read a key")
    )]
    String,
);

impl ApiKey {
    /// The key in `text`, surrounding whitespace dropped; `None` when that
    /// leaves nothing.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        (!text.is_empty()).then(|| Self(text.to_owned()))
    }

    /// The key itself, for a header.
    #[cfg(feature = "net")]
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey([redacted])")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context as _, Result, ensure};

    #[test]
    fn a_key_is_trimmed_and_never_shown() -> Result<()> {
        let key = ApiKey::new("  sk-secret-123 \n").context("a key")?;
        let shown = format!("{key:?}");
        ensure!(!shown.contains("secret"), "Debug shows the key: {shown}");
        ensure!(ApiKey::new("  ").is_none(), "blank is no key");
        Ok(())
    }
}

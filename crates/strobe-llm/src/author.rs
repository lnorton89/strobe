// ============================================================================
// Module:       strobe_llm::author
// Description:  The provider-neutral boundary: a conversation of text and
//               image parts in, the model's text out, streamed as updates.
//
// Dependencies: std::time; crate::{cancel, error}
// ============================================================================

//! The model boundary (`docs/LLM_SHADER_CREATION.md`, "Provider-neutral
//! boundary").
//!
//! An [`Author`] holds one conversation. The caller gives it the system
//! prompt once, then sends turns of [`Part`]s and gets the reply's text
//! back. The provider keeps its own transcript in its own shape (the
//! Anthropic one replays its replies' content blocks unchanged), so nothing
//! here knows a provider's wire format. No tools are offered: the reply is
//! text.

use crate::cancel::CancelToken;
use crate::error::Error;
use std::time::Duration;

/// One piece of a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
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

/// Tokens a conversation has been billed for (I-16).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    /// Tokens sent, pictures, system prompt and replayed history included.
    pub input: u64,
    /// Tokens answered, thinking included where the provider counts it.
    pub output: u64,
}

impl Usage {
    /// Both kinds together.
    #[must_use]
    pub const fn total(self) -> u64 {
        self.input.saturating_add(self.output)
    }

    /// `self` plus `other`.
    #[must_use]
    pub const fn plus(self, other: Self) -> Self {
        Self {
            input: self.input.saturating_add(other.input),
            output: self.output.saturating_add(other.output),
        }
    }
}

/// What a turn tells its caller while it runs. It is called on the thread
/// that called [`Author::send`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Update<'a> {
    /// The next piece of the answer's text. Thinking is not reported.
    Text(&'a str),
    /// The stream is alive: an event arrived, with this much answer text so
    /// far (zero while a model is still thinking). Sent for every event, so
    /// a caller that prints throttles.
    Progress {
        /// Who answers, for a message.
        who: &'a str,
        /// Characters of answer text so far.
        chars: usize,
    },
    /// The request was turned away before any work and will be tried again.
    Retry {
        /// Who answers, for a message.
        who: &'a str,
        /// What happened.
        why: &'a str,
        /// The wait before the next try.
        wait: Duration,
        /// Which retry this will be, from 1.
        retry: u32,
        /// How many there may be.
        of: u32,
    },
}

/// A conversation with a model.
pub trait Author: Send {
    /// What the conversation has used so far, from the provider's own
    /// counts; zero where it gave none.
    fn usage(&self) -> Usage;
    /// Provider and model, for a log (never a key).
    fn describe(&self) -> String;
    /// Starts a conversation with `system` as its system prompt, dropping
    /// any earlier one.
    fn start(&mut self, system: &str);
    /// Sends one user turn and returns the reply's text, reporting it as it
    /// arrives. A turn that fails, [`Error::Cancelled`] included, is taken
    /// back out of the history; what it was billed still counts.
    fn send(
        &mut self,
        turn: Vec<Part>,
        cancel: &CancelToken,
        on_update: &mut dyn FnMut(Update<'_>),
    ) -> Result<String, Error>;
}

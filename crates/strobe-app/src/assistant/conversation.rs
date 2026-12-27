// ============================================================================
// Module:       strobe_app::assistant::conversation
// Description:  What has been said: each request with what was pinned to it,
//               and its answer as far as it has got.
//
// Dependencies: strobe-llm (Error); crate::editor::pins (Excerpt);
//               super::{reply, service}
// ============================================================================

//! The conversation as the chat panel draws it (D1355).
//!
//! An [`Exchange`] is one user turn and the assistant's turn to it, so the
//! turn in flight is the last exchange while its [`Reply`] is
//! [`Reply::Streaming`].

use super::reply::{Parsed, parse};
use super::service::Retry;
use crate::editor::pins::Excerpt;

/// The person's turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// What they typed.
    pub text: String,
    /// What was pinned when they sent it.
    pub excerpts: Vec<Excerpt>,
}

/// The model's turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// Arriving.
    Streaming {
        /// The answer so far.
        text: String,
        /// Whether anything has come back yet: with no text, the model is
        /// thinking.
        heard: bool,
        /// Set while waiting to try again.
        retry: Option<Retry>,
    },
    /// Whole.
    Done {
        /// As the model wrote it.
        text: String,
        /// Its prose and edit blocks.
        parsed: Parsed,
    },
    /// No answer.
    Failed {
        /// What had arrived.
        text: String,
        /// Why, for the panel to word.
        error: strobe_llm::Error,
    },
    /// Stopped by the person.
    Cancelled {
        /// What had arrived.
        text: String,
    },
}

/// A request and its answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    /// The person's turn.
    pub request: Request,
    /// The model's.
    pub reply: Reply,
}

/// The exchanges, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conversation {
    exchanges: Vec<Exchange>,
}

impl Conversation {
    /// The exchanges, oldest first.
    pub fn exchanges(&self) -> &[Exchange] {
        &self.exchanges
    }

    /// A new exchange with nothing answered yet.
    pub(super) fn ask(&mut self, request: Request) {
        self.exchanges.push(Exchange {
            request,
            reply: Reply::Streaming {
                text: String::new(),
                heard: false,
                retry: None,
            },
        });
    }

    /// The next piece of the answer in flight.
    pub(super) fn text(&mut self, piece: &str) {
        if let Some(Reply::Streaming { text, heard, retry }) = self.in_flight() {
            text.push_str(piece);
            *heard = true;
            *retry = None;
        }
    }

    /// The stream in flight is alive.
    pub(super) fn heard(&mut self) {
        if let Some(Reply::Streaming { heard, retry, .. }) = self.in_flight() {
            *heard = true;
            *retry = None;
        }
    }

    /// The request in flight will be tried again.
    pub(super) fn retry(&mut self, notice: Retry) {
        if let Some(Reply::Streaming { retry, .. }) = self.in_flight() {
            *retry = Some(notice);
        }
    }

    /// The end of the turn in flight.
    pub(super) fn finish(&mut self, result: Result<String, strobe_llm::Error>) {
        let Some(reply) = self.in_flight() else {
            return;
        };
        let Reply::Streaming { text, .. } = reply else {
            return;
        };
        let so_far = std::mem::take(text);
        *reply = match result {
            Ok(whole) => Reply::Done {
                parsed: parse(&whole),
                text: whole,
            },
            Err(strobe_llm::Error::Cancelled) => Reply::Cancelled { text: so_far },
            Err(error) => Reply::Failed {
                text: so_far,
                error,
            },
        };
    }

    /// The last reply, while it is still arriving.
    fn in_flight(&mut self) -> Option<&mut Reply> {
        self.exchanges
            .last_mut()
            .map(|exchange| &mut exchange.reply)
            .filter(|reply| matches!(reply, Reply::Streaming { .. }))
    }
}

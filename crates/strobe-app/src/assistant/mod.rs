// ============================================================================
// Module:       strobe_app::assistant
// Description:  The Editor assistant's engine: the conversation, the turn in
//               flight, the prompts, and a reply's edits as a proposal. No UI.
//
// Dependencies: strobe-llm; crate::editor; the modules below
// ============================================================================

//! The assistant beside the code (D1355), without its panel.
//!
//! An [`Assistant`] holds one [`Conversation`] with one
//! [`strobe_llm::Author`]. [`Assistant::send`] builds the turn
//! ([`prompt`]) and runs it on a thread ([`service`]); the frame loop calls
//! [`Assistant::poll`], and the panel draws the conversation. A finished
//! reply's edit blocks ([`reply`]) become a [`Proposal`], which changes the
//! Editor's tabs only when accepted and never writes a file.

pub mod conversation;
pub mod diff;
pub mod prompt;
pub mod proposal;
pub mod reply;
pub mod service;
#[cfg(test)]
mod tests;

use crate::editor::Doc;
pub use conversation::{Conversation, Exchange, Reply, Request};
pub use proposal::Proposal;
use service::{Event, Service, StartError};
use strobe_llm::{Author, Part};

/// Why a request was not sent.
#[derive(Debug, thiserror::Error)]
pub enum SendError {
    /// No provider and model: [`Assistant::connect`] has not been called, or
    /// the last turn's thread died.
    #[error("no model is connected")]
    NotConnected,
    /// Nothing typed.
    #[error("there is nothing to send")]
    Empty,
    /// The turn did not start.
    #[error(transparent)]
    Start(#[from] StartError),
}

/// One conversation with one model.
#[derive(Default)]
pub struct Assistant {
    conversation: Conversation,
    service: Service,
    /// The model's side, while no turn is running.
    author: Option<Box<dyn Author>>,
}

impl Assistant {
    /// Starts a new conversation with `author`, stopping any turn and
    /// forgetting what was said.
    pub fn connect(&mut self, mut author: Box<dyn Author>) {
        author.start(prompt::SYSTEM);
        // Replacing the service cancels its turn and lets its author go.
        self.service = Service::default();
        self.conversation = Conversation::default();
        self.author = Some(author);
    }

    /// Whether there is a model to send to, now or after the running turn.
    pub fn is_connected(&self) -> bool {
        self.author.is_some() || self.service.is_running()
    }

    /// Whether a turn has not finished.
    pub fn is_busy(&self) -> bool {
        self.service.is_running()
    }

    /// Whether the running turn has been asked to stop and has not yet.
    pub fn is_cancelling(&self) -> bool {
        self.service.is_cancelling()
    }

    /// What has been said.
    pub fn conversation(&self) -> &Conversation {
        &self.conversation
    }

    /// Sends `request` about `doc`, whose compile error, if one is showing,
    /// is `error`.
    ///
    /// # Errors
    ///
    /// When nothing was sent; the conversation is as it was.
    pub fn send(
        &mut self,
        request: Request,
        doc: &Doc,
        error: Option<&str>,
    ) -> Result<(), SendError> {
        if request.text.trim().is_empty() {
            return Err(SendError::Empty);
        }
        if self.service.is_running() {
            return Err(StartError::Busy.into());
        }
        let author = self.author.take().ok_or(SendError::NotConnected)?;
        let text = prompt::turn(prompt::Turn {
            request: &request.text,
            excerpts: &request.excerpts,
            doc,
            error,
        });
        self.service.start(author, vec![Part::Text(text)])?;
        self.conversation.ask(request);
        Ok(())
    }

    /// Takes in what has arrived; call once a frame. Returns whether anything
    /// did. Never waits, and allocates nothing when nothing has.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some(event) = self.service.poll() {
            changed = true;
            match event {
                Event::Text(text) => self.conversation.text(&text),
                Event::Progress(_) => self.conversation.heard(),
                Event::Retry(retry) => self.conversation.retry(retry),
                Event::Done { author, result } => {
                    self.author = author;
                    self.conversation.finish(result);
                }
            }
        }
        changed
    }

    /// Stops the running turn; [`Self::poll`] reports it cancelled once the
    /// thread has noticed.
    pub fn cancel(&self) {
        self.service.cancel();
    }

    /// What the last reply would do to `doc`, when it is whole and has edit
    /// blocks.
    pub fn proposal(&self, doc: &Doc) -> Option<Proposal> {
        let Reply::Done { parsed, .. } = &self.conversation.exchanges().last()?.reply else {
            return None;
        };
        (!parsed.blocks.is_empty()).then(|| Proposal::new(doc, parsed))
    }
}

// ============================================================================
// Module:       strobe_app::assistant::service
// Description:  One turn with a model on a worker thread: what it sends back
//               as it arrives, polled by the frame loop, and cancelling it.
//
// Dependencies: std::thread, std::sync::mpsc; strobe-llm
// ============================================================================

//! The thread a turn runs on (D1355).
//!
//! [`Service::start`] moves the [`Author`], which holds the conversation, to
//! a new thread; the last event of the turn, [`Event::Done`], hands it back.
//! [`Service::poll`] never waits, and with no turn running it looks at one
//! `Option` and returns. One turn runs at a time.
//!
//! Dropping the service cancels the turn and does not join the thread: a
//! provider that is slow to notice cannot hold up the app's exit.

use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;
use strobe_llm::{Author, CancelToken, Error, Part, Update};

/// A request that was turned away before any work and will be tried again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retry {
    /// Who answers.
    pub who: String,
    /// What happened.
    pub why: String,
    /// The wait before the next try.
    pub wait: Duration,
    /// Which retry this will be, from 1.
    pub retry: u32,
    /// How many there may be.
    pub of: u32,
}

/// What a turn sends the frame loop.
pub enum Event {
    /// The next piece of the answer.
    Text(String),
    /// The stream is alive, with this many characters of answer so far; zero
    /// while the model is still thinking.
    Progress(usize),
    /// Waiting to try again.
    Retry(Retry),
    /// The turn is over.
    Done {
        /// The conversation, back for the next turn. `None` when its thread
        /// died.
        author: Option<Box<dyn Author>>,
        /// The whole answer, or why there is none.
        result: Result<String, Error>,
    },
}

/// Why a turn did not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// The last turn has not finished.
    #[error("the assistant is still answering")]
    Busy,
    /// No thread for it.
    #[error("the assistant's thread could not start: {0}")]
    Thread(#[from] std::io::Error),
}

struct Running {
    events: Receiver<Event>,
    cancel: CancelToken,
}

/// The turn in progress, if any.
#[derive(Default)]
pub struct Service {
    running: Option<Running>,
}

impl Service {
    /// Sends `turn` to `author` on a new thread.
    ///
    /// # Errors
    ///
    /// While a turn is running, or with no thread; the author is dropped.
    pub fn start(
        &mut self,
        mut author: Box<dyn Author>,
        turn: Vec<Part>,
    ) -> Result<(), StartError> {
        if self.running.is_some() {
            return Err(StartError::Busy);
        }
        let (send, events) = channel();
        let cancel = CancelToken::new();
        let token = cancel.clone();
        // Detached on purpose: see the module's note on dropping.
        std::thread::Builder::new()
            .name("strobe-assistant".to_owned())
            .spawn(move || {
                let result = author.send(turn, &token, &mut |update| forward(&send, update));
                // Nobody is listening only when the service was dropped.
                let _ = send.send(Event::Done {
                    author: Some(author),
                    result,
                });
            })?;
        self.running = Some(Running { events, cancel });
        Ok(())
    }

    /// Whether a turn has not finished, a cancelled one included.
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Whether the running turn has been asked to stop.
    pub fn is_cancelling(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|running| running.cancel.is_cancelled())
    }

    /// Asks the running turn to stop. It still ends with [`Event::Done`].
    pub fn cancel(&self) {
        if let Some(running) = &self.running {
            running.cancel.cancel();
        }
    }

    /// The next event waiting, or `None`. Never waits. After a cancel only
    /// the end is reported, and as cancelled.
    pub fn poll(&mut self) -> Option<Event> {
        let running = self.running.as_ref()?;
        let cancelled = running.cancel.is_cancelled();
        let event = loop {
            match running.events.try_recv() {
                Ok(Event::Done { author, result }) => {
                    let result = if cancelled {
                        Err(Error::Cancelled)
                    } else {
                        result
                    };
                    break Event::Done { author, result };
                }
                Ok(event) if !cancelled => return Some(event),
                Ok(_) => {}
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    break Event::Done {
                        author: None,
                        result: Err(Error::Other("the assistant's thread stopped".to_owned())),
                    };
                }
            }
        };
        self.running = None;
        Some(event)
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// An update, owned and sent on.
fn forward(send: &Sender<Event>, update: Update<'_>) {
    let event = match update {
        Update::Text(text) => Event::Text(text.to_owned()),
        Update::Progress { who: _, chars } => Event::Progress(chars),
        Update::Retry {
            who,
            why,
            wait,
            retry,
            of,
        } => Event::Retry(Retry {
            who: who.to_owned(),
            why: why.to_owned(),
            wait,
            retry,
            of,
        }),
    };
    // Nobody is listening only when the service was dropped.
    let _ = send.send(event);
}

// ============================================================================
// Module:       strobe_gfx::helper
// Description:  What the renderer asks of a link helper (G-15, D996): the
//               request, the ticket the frame thread polls, and the trait a
//               host implements. The renderer knows nothing of processes.
//
// Dependencies: std
// ============================================================================

//! The renderer's side of the link helper.
//!
//! On a driver that holds a process-wide lock through `glLinkProgram`, any
//! link on the frame thread, or on a thread of the same process, stalls every
//! GL call the show makes (measured on the T480, D996). A link in another
//! process does not. A host that can run one implements [`LinkHelper`]: on a
//! program-cache miss the player hands it the sources and the cache key and
//! polls a [`Ticket`]; the helper links on its own context and stores the
//! binary in the cache folder; the player then loads it as an ordinary cache
//! hit. Anything but a stored binary is [`Answer::Failed`], and the scene is
//! then built here, with no blame on the scene for the helper's trouble.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

/// The longest [`Ticket::wait`] blocks. It is a last resort for a host that
/// has stopped answering altogether, set well past anything the host itself
/// allows a job (start-up, delivery and a two-minute link, twice over, D1056),
/// so the host decides how a slow link ends and the waiter never cuts a
/// link short and builds the program itself.
pub const WAIT_LIMIT: Duration = Duration::from_secs(400);

/// One program to link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// The program cache's key for these sources.
    pub key: String,
    /// The vertex stage's source.
    pub vertex: String,
    /// The fragment stage's source.
    pub fragment: String,
    /// A scene the library is being prepared with, not one somebody asked
    /// for: linked after every other request that is waiting.
    pub background: bool,
    /// The format of the target this program draws into, for a driver that
    /// finishes a program at its first draw into one: the helper then makes
    /// that draw, with no pixel in it, before it answers (D1178). `None`
    /// where the driver is done when the link is.
    pub first_draw: Option<crate::gl::Format>,
    /// The cache the binary is stored in, so the host can read what the
    /// helper just wrote on its own thread and hand the bytes back with the
    /// answer (D1123). `None` leaves the frame thread to read the file.
    pub cache: Option<crate::progcache::ProgramCache>,
}

/// What a load is told when the helper died on its program twice.
pub const REFUSED: &str = "the graphics driver crashed twice compiling it";

/// What a load is told when the helper was still linking its program after
/// [`Answer::TimedOut`]'s limit (two minutes) and was ended.
pub const TIMED_OUT: &str = "it was still compiling after two minutes";

/// How a request went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// The binary is in the cache folder under the request's key.
    Stored,
    /// Anything else: the helper is gone, late, or the link or the store
    /// failed. The caller builds the program itself.
    Failed,
    /// The helper died on this very request twice (a program that crashes
    /// the driver): the caller must not build it itself, which would crash
    /// the app, and fails the load instead.
    Refused,
    /// The helper had the request and was still linking after the host's
    /// limit (two minutes) and was ended. Nothing crashed, so it is not
    /// tried again; and it is not built on the frame thread either, which
    /// would freeze the show for as long. The load fails.
    TimedOut,
    /// A background job (the library's preparation) was cut short twice to
    /// let a scene somebody asked for through: it is too slow to prepare
    /// behind a show for this run. The preparation skips it, and does not
    /// build it on the frame thread or mark the scene as broken.
    Deferred,
}

/// A host's link helper.
pub trait LinkHelper {
    /// Queues `request`. A helper that is gone returns [`Ticket::lost`].
    fn submit(&self, request: Request) -> Ticket;

    /// Whether it can still take work: a helper that has given up for the
    /// run says no, and the player builds on the frame thread as before.
    fn available(&self) -> bool {
        true
    }
}

/// The frame thread's end of one request.
#[derive(Debug)]
pub struct Ticket {
    replies: Receiver<Reply2>,
    answered: RefCell<Option<Reply2>>,
    cancelled: Arc<AtomicBool>,
}

/// The helper's end of one request.
#[derive(Debug)]
pub struct Reply {
    sender: Sender<Reply2>,
    cancelled: Arc<AtomicBool>,
}

/// An answer and the binary that came with it, when the host read it.
type Reply2 = (Answer, Option<crate::progcache::Binary>);

/// A ticket and its reply.
pub fn ticket() -> (Ticket, Reply) {
    let (sender, replies) = channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    (
        Ticket {
            replies,
            answered: RefCell::new(None),
            cancelled: Arc::clone(&cancelled),
        },
        Reply { sender, cancelled },
    )
}

impl Reply {
    /// Whether the ticket was dropped: nobody wants the answer, and a
    /// request not started need not be.
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// Answers the request.
    pub fn send(self, answer: Answer) {
        self.send_with(answer, None);
    }

    /// Answers [`Answer::Stored`] with the stored binary's bytes, which the
    /// host read so the frame thread need not (D1123).
    pub fn send_with(self, answer: Answer, binary: Option<crate::progcache::Binary>) {
        // A ticket dropped meanwhile means nobody is waiting.
        let _ = self.sender.send((answer, binary));
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Ticket {
    /// A ticket that is already answered [`Answer::Failed`], for a helper
    /// that is gone.
    pub fn lost() -> Self {
        let (ticket, reply) = ticket();
        reply.send(Answer::Failed);
        ticket
    }

    /// Whether [`Self::wait`] will not wait. A poll with no driver call,
    /// cheap enough for every frame.
    pub fn is_ready(&self) -> bool {
        let mut answered = self.answered.borrow_mut();
        if answered.is_none() {
            *answered = match self.replies.try_recv() {
                Ok(answer) => Some(answer),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some((Answer::Failed, None)),
            };
        }
        answered.is_some()
    }

    /// The answer, waiting for it at most [`WAIT_LIMIT`].
    pub fn wait(self) -> Answer {
        self.wait_with_binary().0
    }

    /// [`Self::wait`], and the stored binary when the host read it for us.
    pub fn wait_with_binary(self) -> (Answer, Option<crate::progcache::Binary>) {
        if let Some(answer) = self.answered.take() {
            return answer;
        }
        match self.replies.recv_timeout(WAIT_LIMIT) {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Timeout) => {
                log::error!(
                    "link helper: no answer in {} s; building on this thread instead",
                    WAIT_LIMIT.as_secs()
                );
                (Answer::Failed, None)
            }
            Err(RecvTimeoutError::Disconnected) => (Answer::Failed, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_is_ready_once_answered_and_dropping_it_cancels() -> anyhow::Result<()> {
        let (ticket, reply) = ticket();
        assert!(!ticket.is_ready(), "nothing answered yet");
        assert!(!reply.cancelled(), "a held ticket is wanted");
        reply.send(Answer::Stored);
        assert!(ticket.is_ready(), "answered");
        assert_eq!(ticket.wait(), Answer::Stored, "the answer comes through");

        let (ticket, reply) = super::ticket();
        drop(ticket);
        assert!(reply.cancelled(), "a dropped ticket cancels the request");

        let (ticket, reply) = super::ticket();
        drop(reply);
        assert!(ticket.is_ready(), "a helper that went away answers");
        assert_eq!(ticket.wait(), Answer::Failed, "as a failure");
        assert!(Ticket::lost().is_ready(), "a lost ticket is ready");
        Ok(())
    }
}

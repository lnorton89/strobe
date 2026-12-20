// ============================================================================
// Module:       strobe_gfx::gl::worker
// Description:  The link worker (G-15, D996): a second GL context that
//               shares objects with the frame thread's, owned by a thread
//               that compiles and links scene programs, so a driver with no
//               background compile never holds a frame for a link.
//
// Dependencies: crate::gl (Gl, LinkFailure), crate::progcache (Binary)
// ============================================================================

//! Compiling and linking off the frame thread, on drivers that have no
//! `KHR_parallel_shader_compile` (D994, D996).
//!
//! The T480's native driver links a scene's programs on the calling thread:
//! 600 to 760 ms for one scene, with the output and the control window both
//! waiting. The driver's own answer to that is its compiler threads, and
//! this driver has none. So Strobe makes the thread: a second context,
//! created with the first's share list, is made current on a worker thread
//! that owns its own [`Gl`] (which is `!Send`, so it is built there and never
//! leaves). The frame thread sends it the two sources of a program and gets
//! back a handle.
//!
//! ## What crosses threads
//!
//! Only plain values. A job is two strings and a flag. A result is either
//! a [`LinkFailure`] (strings) or a [`RemoteProgram`]: the raw program name
//! and a way to ask the worker to delete it. A program name is valid in
//! every context of the share group once the work that made it has
//! finished, which is why the worker ends each job with `glFinish`. The
//! frame thread then turns the handle into an ordinary
//! [`Program`](super::Program) of its own context
//! ([`Gl::adopt_program`]), whose `Drop` deletes it there.
//!
//! A [`RemoteProgram`] nobody adopts (a scene cancelled while it built, a
//! ticket dropped) deletes itself the other way: its `Drop` sends the name
//! back to the worker, which deletes it on its own context. If the worker is
//! gone the context's destruction frees the object with the rest of the
//! share group.
//!
//! ## Failure is a fallback, not an error
//!
//! A host asks for a worker only when the driver does not compile in the
//! background, and a context that cannot be shared or made current without a
//! surface is no worker: the caller logs it once and builds on the frame
//! thread as before ([`Gl::submit_link`] answers `None`). A worker that dies
//! mid-job leaves tickets that answer `None` from [`Ticket::wait`], and the
//! scene builder then builds that program on its own thread.

#![cfg_attr(
    not(feature = "native"),
    expect(
        dead_code,
        reason = "only the native context providers spawn a worker; the browser build has none"
    )
)]

use super::{Gl, LinkFailure};
use crate::progcache::Binary;
use std::any::Any;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

/// What the worker thread is told.
enum Command {
    /// Build one program.
    Build(Job),
    /// Delete a program nobody adopted.
    Delete(glow::Program),
    /// Leave the loop; pending commands are dropped with the context.
    Stop,
}

/// One program to build: plain data, so it crosses threads.
struct Job {
    vertex: String,
    fragment: String,
    keep_binary: bool,
    /// A scene the library is being prepared with, not one somebody asked
    /// for: built after every other job that is waiting.
    background: bool,
    /// Set when the ticket is dropped: the build is skipped.
    cancelled: Arc<AtomicBool>,
    reply: Sender<Outcome>,
    deleter: Sender<Command>,
}

/// How a build went.
pub enum Outcome {
    /// Linked, with the driver's binary when it was asked for and gave one.
    Linked {
        /// The program, still the worker's until adopted.
        program: RemoteProgram,
        /// For the program cache.
        binary: Option<Binary>,
    },
    /// The stage at fault, with the driver's log.
    Failed(LinkFailure),
    /// The worker's context was reset or lost, so the build says nothing
    /// about the scene: the caller builds it again, here (R-07). Never a
    /// compile error, which would mark a good scene as broken.
    Lost,
}

/// How long a stopping worker is given to leave a driver call before it is
/// let go (its thread ends, and frees its context, if the driver ever
/// returns).
const STOP_PATIENCE: std::time::Duration = std::time::Duration::from_secs(3);

/// The longest [`Ticket::wait`] blocks for an answer. A link takes up to
/// tens of seconds on a slow driver; a driver that has not answered in
/// this long is stuck, and the wait gives up rather than freeze the show.
const WAIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether a failed build says nothing about the scene: the context was
/// reset, or the driver failed without a word (no log, which a real
/// compile or link error always has).
pub(super) fn is_lost_build(reset: bool, failure: &LinkFailure) -> bool {
    let log = match failure {
        LinkFailure::Vertex(log) | LinkFailure::Fragment(log) | LinkFailure::Link(log) => log,
    };
    reset || log.trim().is_empty()
}

/// A linked program that belongs to the worker's context until the frame
/// thread's context adopts it ([`Gl::adopt_program`]).
pub struct RemoteProgram {
    raw: glow::Program,
    adopted: bool,
    deleter: Sender<Command>,
}

impl RemoteProgram {
    /// The program name, once the frame thread's context owns it. The one
    /// caller is [`Gl::adopt_program`].
    pub(super) fn into_raw(mut self) -> glow::Program {
        self.adopted = true;
        self.raw
    }
}

impl Drop for RemoteProgram {
    fn drop(&mut self) {
        if !self.adopted {
            // A stopped worker has nothing to delete with; the context's
            // destruction frees the object.
            let _ = self.deleter.send(Command::Delete(self.raw));
        }
    }
}

impl std::fmt::Debug for RemoteProgram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteProgram")
            .field("adopted", &self.adopted)
            .finish_non_exhaustive()
    }
}

/// Where a ticket's result is.
enum Poll {
    Waiting,
    Done(Outcome),
    Lost,
}

/// The claim on one program being built.
pub struct Ticket {
    replies: Receiver<Outcome>,
    state: RefCell<Poll>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Ticket {
    /// A ticket whose worker is already gone: [`Self::is_ready`] is true and
    /// [`Self::wait`] answers `None`.
    pub fn lost() -> Self {
        Self {
            replies: channel().1,
            state: RefCell::new(Poll::Lost),
            cancelled: Arc::new(AtomicBool::new(true)),
        }
    }

    /// Whether [`Self::wait`] will not wait: the worker has answered (or
    /// stopped). A poll with no driver call, cheap enough for every frame.
    pub fn is_ready(&self) -> bool {
        let mut state = self.state.borrow_mut();
        if matches!(*state, Poll::Waiting) {
            match self.replies.try_recv() {
                Ok(outcome) => *state = Poll::Done(outcome),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => *state = Poll::Lost,
            }
        }
        !matches!(*state, Poll::Waiting)
    }

    /// The result, waiting for the worker if it is not done. `None` when
    /// the worker stopped before it answered.
    pub fn wait(self) -> Option<Outcome> {
        let state = self.state.replace(Poll::Lost);
        match state {
            Poll::Done(outcome) => Some(outcome),
            Poll::Lost => None,
            Poll::Waiting => match self.replies.recv_timeout(WAIT_LIMIT) {
                Ok(outcome) => Some(outcome),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    log::error!(
                        "link worker: no answer in {} s; the driver looks stuck, building on this thread instead",
                        WAIT_LIMIT.as_secs()
                    );
                    Some(Outcome::Lost)
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
            },
        }
    }
}

impl std::fmt::Debug for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ticket").finish_non_exhaustive()
    }
}

/// What the worker has done, read from the frame thread.
#[derive(Debug, Default)]
struct Counts {
    compiles: AtomicU64,
    links: AtomicU64,
}

/// The worker thread and the way to reach it. Dropping it stops the thread
/// and destroys its context, before the frame thread's context goes.
#[derive(Debug)]
pub struct LinkWorker {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
    counts: Arc<Counts>,
    /// Set by the thread as its last act, so a stop can wait for it for a
    /// bounded time instead of joining a thread stuck in the driver.
    exited: Arc<AtomicBool>,
}

/// What a context provider hands the worker thread: a context made current
/// on it, as the guard that keeps it alive, and the [`Gl`] built on it.
pub(super) type Setup = Result<(Gl, Box<dyn Any>), String>;

impl LinkWorker {
    /// Starts the worker thread. `setup` runs on it first and must make a
    /// shared context current there and build the worker's [`Gl`] from it
    /// ([`Gl::from_loader_for_worker`]); an error is returned here, and the
    /// caller goes without a worker.
    pub(super) fn spawn(setup: impl FnOnce() -> Setup + Send + 'static) -> Result<Self, String> {
        let (commands, inbox) = channel::<Command>();
        let (started, hello) = channel::<Result<(), String>>();
        let counts = Arc::new(Counts::default());
        let seen = Arc::clone(&counts);
        let exited = Arc::new(AtomicBool::new(false));
        let done = Arc::clone(&exited);
        let thread = std::thread::Builder::new()
            .name("gl-link".to_string())
            .spawn(move || {
                let (gl, guard) = match setup() {
                    Ok(made) => made,
                    Err(why) => {
                        // Nobody left to tell means the host stopped waiting.
                        let _ = started.send(Err(why));
                        return;
                    }
                };
                // As above: a host that stopped waiting needs no hello.
                let _ = started.send(Ok(()));
                serve(&gl, &inbox, &seen);
                // The objects go before the context that owns them.
                drop(gl);
                drop(guard);
                done.store(true, Ordering::Release);
            })
            .map_err(|e| format!("link worker thread: {e}"))?;
        match hello.recv() {
            Ok(Ok(())) => Ok(Self {
                commands,
                thread: Some(thread),
                counts,
                exited,
            }),
            Ok(Err(why)) => {
                // The thread already reported its failure and is leaving;
                // a panic inside it has nothing more to add.
                let _ = thread.join();
                Err(why)
            }
            Err(_) => {
                // Same: only the exit is awaited, its result says nothing new.
                let _ = thread.join();
                Err("the link worker thread ended before it started".to_string())
            }
        }
    }

    /// Queues one program; `None` when the worker has stopped.
    pub(super) fn submit(
        &self,
        vertex: &str,
        fragment: &str,
        keep_binary: bool,
        background: bool,
    ) -> Option<Ticket> {
        let (reply, replies) = channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let job = Job {
            vertex: vertex.to_string(),
            fragment: fragment.to_string(),
            keep_binary,
            background,
            cancelled: Arc::clone(&cancelled),
            reply,
            deleter: self.commands.clone(),
        };
        self.commands.send(Command::Build(job)).ok()?;
        Some(Ticket {
            replies,
            state: RefCell::new(Poll::Waiting),
            cancelled,
        })
    }

    /// Shader stages compiled and programs linked so far, on the worker.
    pub(super) fn counts(&self) -> (u64, u64) {
        (
            self.counts.compiles.load(Ordering::Relaxed),
            self.counts.links.load(Ordering::Relaxed),
        )
    }
}

impl LinkWorker {
    /// Tells the thread to stop and lets it go without waiting for it: for a
    /// context that was lost to a GPU reset, where the thread may be stuck
    /// in a driver call that never returns and a join would hang the
    /// recovery (R-07). The thread ends and destroys its context if the
    /// driver ever lets it.
    pub(super) fn abandon(mut self) {
        // A worker that already stopped has nothing to be told.
        let _ = self.commands.send(Command::Stop);
        self.thread.take();
    }
}

impl Drop for LinkWorker {
    fn drop(&mut self) {
        // A worker that already stopped has nothing to be told.
        let _ = self.commands.send(Command::Stop);
        let Some(thread) = self.thread.take() else {
            return;
        };
        // A link can run for tens of seconds on a slow driver, and quitting
        // must not wait for it: after a few seconds the thread is let go,
        // and it frees its context if the driver ever returns.
        let limit = std::time::Instant::now() + STOP_PATIENCE;
        while !self.exited.load(Ordering::Acquire) && std::time::Instant::now() < limit {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if self.exited.load(Ordering::Acquire) {
            // Only the exit matters here; there is nothing to do with a panic.
            let _ = thread.join();
        } else {
            log::warn!(
                "link worker: still inside a driver call after {} s; leaving it behind",
                STOP_PATIENCE.as_secs()
            );
        }
    }
}

/// The worker's loop, on its own thread and context. Jobs somebody asked
/// for run before the ones that only prepare the library, and a job whose
/// ticket was dropped is skipped.
fn serve(gl: &Gl, inbox: &Receiver<Command>, seen: &Counts) {
    let mut asked = VecDeque::new();
    let mut background = VecDeque::new();
    loop {
        if asked.is_empty() && background.is_empty() {
            let Ok(command) = inbox.recv() else {
                return;
            };
            if !take(gl, command, &mut asked, &mut background) {
                return;
            }
        }
        while let Ok(command) = inbox.try_recv() {
            if !take(gl, command, &mut asked, &mut background) {
                return;
            }
        }
        if let Some(job) = asked.pop_front().or_else(|| background.pop_front()) {
            build(gl, job, seen);
        }
    }
}

/// Files one command; `false` when it says to stop.
fn take(
    gl: &Gl,
    command: Command,
    asked: &mut VecDeque<Job>,
    background: &mut VecDeque<Job>,
) -> bool {
    match command {
        Command::Build(job) if job.background => background.push_back(job),
        Command::Build(job) => asked.push_back(job),
        Command::Delete(raw) => gl.delete_unadopted(raw),
        Command::Stop => return false,
    }
    true
}

/// Builds one job and sends the answer.
fn build(gl: &Gl, job: Job, seen: &Counts) {
    let Job {
        vertex,
        fragment,
        keep_binary,
        background: _,
        cancelled,
        reply,
        deleter,
    } = job;
    if cancelled.load(Ordering::Relaxed) {
        return;
    }
    let began = std::time::Instant::now();
    let outcome = if gl.is_lost() {
        Outcome::Lost
    } else {
        built(gl, &vertex, &fragment, keep_binary, deleter)
    };
    log::debug!(
        "link worker: built in {:.0} ms",
        began.elapsed().as_secs_f64() * 1000.0
    );
    seen.compiles.store(gl.shader_compiles(), Ordering::Relaxed);
    seen.links.store(gl.program_links(), Ordering::Relaxed);
    // A ticket dropped while the build ran: the program deletes itself
    // through the queue.
    let _ = reply.send(outcome);
}

/// One build's outcome, with a failure on a reset context told apart from
/// a scene's own error.
fn built(
    gl: &Gl,
    vertex: &str,
    fragment: &str,
    keep_binary: bool,
    deleter: Sender<Command>,
) -> Outcome {
    match gl.build_program(vertex, fragment, keep_binary) {
        Ok((program, binary)) => Outcome::Linked {
            program: RemoteProgram {
                raw: program.into_raw(),
                adopted: false,
                deleter,
            },
            binary,
        },
        Err(failure) => {
            let reset = gl.reset_status().is_reset();
            if is_lost_build(reset, &failure) {
                log::warn!(
                    "link worker: its context looks lost; the build is retried on the frame thread"
                );
                if reset {
                    gl.mark_lost();
                }
                Outcome::Lost
            } else {
                Outcome::Failed(failure)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_on_a_reset_context_or_with_no_log_is_not_the_scenes_fault() -> anyhow::Result<()> {
        let error = LinkFailure::Fragment("0:3: 'x' : undeclared identifier".to_string());
        assert!(
            !is_lost_build(false, &error),
            "a real compile error with a log is the scene's"
        );
        assert!(
            is_lost_build(true, &error),
            "the same error on a context the driver reset says nothing about the scene"
        );
        assert!(
            is_lost_build(false, &LinkFailure::Link("  \n".to_string())),
            "a failure with no words from the driver is a lost context, not a compile error"
        );
        Ok(())
    }
}

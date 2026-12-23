// ============================================================================
// Module:       strobe_app::worker
// Description:  One thread that runs jobs in the order they were handed over
//               and gives each one's result back to whoever asks, so the
//               frame loop can hand off work that waits on a disk or on the
//               network.
//
// Dependencies: std::thread, std::sync (mpsc, Mutex, Condvar); log
// ============================================================================

//! A thread for work the frame must not wait for (D1213, D1214).
//!
//! Writing a preset waits for the disk, and opening or closing an NDI sender
//! waits for a runtime whose time is not Strobe's. Both are handed to a
//! [`Worker`]: [`Worker::submit`] costs a channel send, the jobs run one
//! after another in the order they were handed over (so a save and the
//! delete after it land in that order), and [`Worker::poll`] hands back what
//! each returned, without waiting.
//!
//! [`Worker::settle`] waits until every job handed over so far has run. That
//! is for a thread that is about to read what the jobs write, and for
//! quitting; the frame loop never calls it while a show plays.
//!
//! If the thread cannot be started, each job runs where it is handed over:
//! slower, and nothing is lost.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// A job: run once on the worker's thread, giving a `T` back.
type Job<T> = Box<dyn FnOnce() -> T + Send>;

/// What the worker's thread and its handles share.
struct Shared<T> {
    /// Where jobs are handed over; `None` when no thread took them.
    jobs: Option<Sender<Job<T>>>,
    /// Where results come back.
    results: Sender<T>,
    /// Jobs handed over and not yet finished.
    pending: Mutex<usize>,
    /// Signalled when `pending` falls.
    finished: Condvar,
}

impl<T> Shared<T> {
    fn pending(&self) -> MutexGuard<'_, usize> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One job is over: count it and wake whoever waits.
    fn done(&self, result: T) {
        // The receiver is gone only when the worker's owner is.
        let _ = self.results.send(result);
        let mut pending = self.pending();
        *pending = pending.saturating_sub(1);
        self.finished.notify_all();
    }
}

/// A way to hand a [`Worker`] more jobs from anywhere, a job included.
pub(crate) struct Handle<T>(Arc<Shared<T>>);

impl<T> Clone for Handle<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: Send + 'static> Handle<T> {
    /// Hands `job` over. It runs after every job handed over before it.
    pub(crate) fn submit(&self, job: impl FnOnce() -> T + Send + 'static) {
        *self.0.pending() += 1;
        let job: Job<T> = Box::new(job);
        let unsent = match &self.0.jobs {
            Some(jobs) => jobs.send(job).err().map(|unsent| unsent.0),
            None => Some(job),
        };
        // No thread to take it: it runs here, so nothing is lost.
        if let Some(job) = unsent {
            let result = job();
            self.0.done(result);
        }
    }

    /// Waits until every job handed over so far has run.
    pub(crate) fn settle(&self) {
        let mut pending = self.0.pending();
        while *pending > 0 {
            pending = self
                .0
                .finished
                .wait(pending)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// [`Self::settle`], giving up after `limit`. Returns whether every job
    /// has run.
    pub(crate) fn settle_within(&self, limit: Duration) -> bool {
        let until = Instant::now() + limit;
        let mut pending = self.0.pending();
        while *pending > 0 {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            pending = self
                .0
                .finished
                .wait_timeout(pending, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }
}

/// The thread, and where its results are read.
pub(crate) struct Worker<T> {
    handle: Handle<T>,
    results: Mutex<Receiver<T>>,
}

impl<T: Send + 'static> Worker<T> {
    /// Starts the thread, named `name` in a debugger and a crash report.
    pub(crate) fn new(name: &str) -> Self {
        let (jobs, taken) = mpsc::channel::<Job<T>>();
        let (results, read) = mpsc::channel();
        let shared = Arc::new(Shared {
            jobs: Some(jobs),
            results: results.clone(),
            pending: Mutex::new(0),
            finished: Condvar::new(),
        });
        let on_thread = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                while let Ok(job) = taken.recv() {
                    let result = job();
                    on_thread.done(result);
                }
            });
        let shared = match spawned {
            Ok(_) => shared,
            Err(error) => {
                log::warn!("{name}: no thread ({error}); its work is done where it is asked for");
                Arc::new(Shared {
                    jobs: None,
                    results,
                    pending: Mutex::new(0),
                    finished: Condvar::new(),
                })
            }
        };
        Self {
            handle: Handle(shared),
            results: Mutex::new(read),
        }
    }

    /// A handle to hand jobs over with.
    pub(crate) fn handle(&self) -> Handle<T> {
        self.handle.clone()
    }

    /// Hands `job` over ([`Handle::submit`]).
    pub(crate) fn submit(&self, job: impl FnOnce() -> T + Send + 'static) {
        self.handle.submit(job);
    }

    /// The result of a job that has finished, oldest first, or `None` when
    /// none is waiting. Never waits.
    pub(crate) fn poll(&self) -> Option<T> {
        self.results
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_recv()
            .ok()
    }

    /// Waits until every job handed over so far has run ([`Handle::settle`]).
    pub(crate) fn settle(&self) {
        self.handle.settle();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    /// A job that waits to be let go, to stand for a slow disk or network.
    fn gate() -> (Sender<()>, impl FnOnce() + Send + 'static) {
        let (open, wait) = mpsc::channel::<()>();
        (open, move || {
            let _ = wait.recv();
        })
    }

    #[test]
    fn handing_a_job_over_does_not_wait_for_it_and_its_result_comes_back() -> Result<()> {
        let worker = Worker::new("test-worker");
        let (open, wait) = gate();
        let began = Instant::now();
        worker.submit(move || {
            wait();
            7
        });
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "the caller is not held while the job waits"
        );
        assert_eq!(worker.poll(), None, "nothing is back while it waits");
        assert!(
            !worker.handle().settle_within(Duration::from_millis(30)),
            "and it is not settled"
        );
        open.send(()).map_err(|e| anyhow!("{e}"))?;
        worker.settle();
        assert_eq!(worker.poll(), Some(7), "the result is back");
        assert_eq!(worker.poll(), None, "once");
        Ok(())
    }

    #[test]
    fn jobs_run_in_the_order_they_were_handed_over() -> Result<()> {
        let worker = Worker::new("test-worker");
        let (open, wait) = gate();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let first = Arc::clone(&seen);
        worker.submit(move || {
            wait();
            first.lock().unwrap_or_else(PoisonError::into_inner).push(0);
        });
        for at in 1..20 {
            let seen = Arc::clone(&seen);
            // A job may hand over another: it runs after those already there.
            let handle = worker.handle();
            worker.submit(move || {
                seen.lock().unwrap_or_else(PoisonError::into_inner).push(at);
                if at == 1 {
                    let seen = Arc::clone(&seen);
                    handle.submit(move || {
                        seen.lock().unwrap_or_else(PoisonError::into_inner).push(99);
                    });
                }
            });
        }
        open.send(()).map_err(|e| anyhow!("{e}"))?;
        worker.settle();
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let mut wanted: Vec<i32> = (0..20).collect();
        wanted.push(99);
        assert_eq!(seen, wanted, "each after the ones before it");
        Ok(())
    }
}

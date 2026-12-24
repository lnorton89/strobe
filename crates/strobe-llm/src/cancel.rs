// ============================================================================
// Module:       strobe_llm::cancel
// Description:  The flag that stops a turn, shared between the thread that
//               sends and whoever wants it stopped.
//
// Dependencies: std::sync, std::time
// ============================================================================

//! Cancellation (D1285). A token is for one turn: once set it stays set, so
//! the next turn takes a new one.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(feature = "net")]
use std::time::Duration;
#[cfg(feature = "net")]
use std::time::Instant;

/// How often a wait looks at the flag.
#[cfg(feature = "net")]
pub(crate) const POLL: Duration = Duration::from_millis(50);

/// A shared cancel flag; clones are the same flag.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// A token that is not cancelled.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks whatever holds a clone to stop.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether [`Self::cancel`] was called.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// Waits `wait`, or less if cancelled meanwhile; whether the whole wait
    /// passed without that.
    #[cfg(feature = "net")]
    pub(crate) fn sleep(&self, wait: Duration) -> bool {
        let started = Instant::now();
        loop {
            if self.is_cancelled() {
                return false;
            }
            let left = wait.saturating_sub(started.elapsed());
            if left.is_zero() {
                return true;
            }
            std::thread::sleep(left.min(POLL));
        }
    }
}

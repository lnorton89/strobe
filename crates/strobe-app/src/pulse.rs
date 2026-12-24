// ============================================================================
// Module:       strobe_app::pulse
// Description:  Keeps the frame loop turning while Windows holds it, as it
//               does for as long as a window is dragged or resized.
//
// Dependencies: none
// ============================================================================

//! The show goes on while a window is dragged (D1350).
//!
//! Pressing a window's title bar or edge hands the thread to a loop inside
//! Windows until the button comes up. winit's own loop does not turn
//! meanwhile, so nothing asks for the next frame and the projector stands
//! still for as long as the operator holds the control window.
//!
//! That inner loop does deliver messages. So the frame loop says each turn
//! when it means to be back ([`Pulse::back_at`]), and a thread that finds it
//! late by [`GRACE`] sends it one event, which Windows delivers and which
//! turns the loop once. While the loop is turned that way the thread is on
//! time instead of late, so frames keep their pace.
//!
//! A loop that is late because it works (a shader compiles) finds that one
//! event when it is done: a second is not sent until the first was taken.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How late the loop may be before it is held rather than busy: two frames.
const GRACE: Duration = Duration::from_millis(34);

/// The longest the thread sleeps, so it ends soon after the app does.
const LONGEST: Duration = Duration::from_millis(100);

/// The shortest, so a loop that is always due is not asked without end.
const SHORTEST: Duration = Duration::from_millis(1);

/// What the loop and the thread share.
#[derive(Debug)]
struct Shared {
    start: Instant,
    /// When the loop means to be back, in microseconds from `start`.
    back: AtomicU64,
    /// An event is on its way and was not taken yet.
    sent: AtomicBool,
    /// The loop's last turn was one of ours.
    held: AtomicBool,
    stop: AtomicBool,
}

impl Shared {
    fn new(start: Instant) -> Self {
        Self {
            start,
            back: AtomicU64::new(u64::MAX),
            sent: AtomicBool::new(false),
            held: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        }
    }

    /// Whether to send an event at `now`, and how long to sleep after.
    fn look(&self, now: Instant) -> (bool, Duration) {
        let now = micros(now.saturating_duration_since(self.start));
        let grace = if self.held.load(Ordering::Relaxed) {
            Duration::ZERO
        } else {
            GRACE
        };
        let at = self
            .back
            .load(Ordering::Relaxed)
            .saturating_add(micros(grace));
        if now < at {
            let left = Duration::from_micros(at - now);
            return (false, left.clamp(SHORTEST, LONGEST));
        }
        (!self.sent.swap(true, Ordering::Relaxed), SHORTEST)
    }

    fn back_at(&self, wake: Instant, held: bool) {
        let at = micros(wake.saturating_duration_since(self.start));
        self.back.store(at, Ordering::Relaxed);
        self.held.store(held, Ordering::Relaxed);
        self.sent.store(false, Ordering::Relaxed);
    }
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

/// The thread that turns a held loop; it ends when this is dropped.
#[derive(Debug)]
pub struct Pulse {
    shared: Arc<Shared>,
}

impl Pulse {
    /// Starts the thread where the system holds the loop, which is Windows.
    /// `send` puts an event in the loop's mailbox and says whether there
    /// still is a loop.
    pub fn start(send: impl Fn() -> bool + Send + 'static) -> Option<Self> {
        if !cfg!(windows) {
            return None;
        }
        let shared = Arc::new(Shared::new(Instant::now()));
        let theirs = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name("strobe-pulse".into())
            .spawn(move || {
                while !theirs.stop.load(Ordering::Relaxed) {
                    let (due, rest) = theirs.look(Instant::now());
                    if due && !send() {
                        return;
                    }
                    std::thread::sleep(rest);
                }
            });
        match spawned {
            Ok(_) => Some(Self { shared }),
            Err(error) => {
                log::warn!("the show stops while a window is dragged: no thread ({error})");
                None
            }
        }
    }

    /// The loop has turned and means to be back at `wake`. `held` when the
    /// turn was one this thread asked for.
    pub fn back_at(&self, wake: Instant, held: bool) {
        self.shared.back_at(wake, held);
    }
}

impl Drop for Pulse {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(16);

    #[test]
    fn a_loop_that_turns_on_time_is_left_alone() {
        let start = Instant::now();
        let shared = Shared::new(start);
        assert!(!shared.look(start).0, "nothing before its first turn");
        for frame in 0..100 {
            let now = start + FRAME * frame;
            shared.back_at(now + FRAME, false);
            let (due, rest) = shared.look(now + FRAME + Duration::from_millis(5));
            assert!(!due, "a little late is not held");
            assert!(rest <= LONGEST, "and it looks again soon");
        }
    }

    #[test]
    fn a_held_loop_is_turned_once_a_frame() {
        let start = Instant::now();
        let shared = Shared::new(start);
        shared.back_at(start + FRAME, false);
        let mut now = start;
        let mut turns = 0;
        // Windows holds the loop for a second: only our events turn it.
        while now < start + Duration::from_secs(1) {
            let (due, rest) = shared.look(now);
            if due {
                turns += 1;
                shared.back_at(now + FRAME, true);
            }
            now += rest;
        }
        assert!((55..=63).contains(&turns), "its own pace: {turns} turns");
        shared.back_at(now + FRAME, false);
        let late = now + FRAME + Duration::from_millis(5);
        assert!(!shared.look(late).0, "let go, it is left alone again");
    }

    #[test]
    fn a_busy_loop_finds_one_event_and_no_more() {
        let start = Instant::now();
        let shared = Shared::new(start);
        shared.back_at(start, false);
        let asked = (0..500_u32)
            .filter(|n| shared.look(start + Duration::from_millis(10) * *n).0)
            .count();
        assert_eq!(asked, 1, "five seconds of compiling");
    }
}

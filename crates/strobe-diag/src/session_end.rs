// ============================================================================
// Module:       strobe_diag::session_end
// Description:  Noticing that Windows is shutting down, restarting or logging
//               off, and holding it for the seconds a clean exit takes.
//
// Dependencies: crate::native (a hidden window of its own); std atomics
// ============================================================================

//! The end of the Windows session (D1281).
//!
//! A shutdown, a restart and a log-off are not a close: Windows sends every
//! top-level window `WM_QUERYENDSESSION` and then `WM_ENDSESSION`, and ends
//! the process as soon as they have all answered. winit handles neither, so
//! Strobe was ended in the middle of a frame. The last changes to the
//! settings and the playlist were lost, and the run marker stayed behind: a
//! show machine switched off with Strobe running said "stopped unexpectedly"
//! the next day, and the day after opened no scene at all.
//!
//! [`watch`] makes a window nobody sees, on a thread of its own. When the
//! session ends it sets [`requested`], which the event loop reads each turn
//! to exit as it does for a close, and does not answer Windows until the
//! process is gone or 4.5 seconds have passed. Windows gives a window five
//! seconds before it calls it hung.
//!
//! The same messages come from an installer that needs Strobe's files
//! closed (the Restart Manager), and are answered the same way. Other
//! systems end a session with a signal or a close, so there is nothing to
//! watch there.

use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(any(windows, test))]
use std::time::{Duration, Instant};

/// How long Windows is kept waiting for the exit.
#[cfg(any(windows, test))]
const LONGEST: Duration = Duration::from_millis(4500);

/// `WM_QUERYENDSESSION`: may the session end?
#[cfg(any(windows, test))]
const QUERY: u32 = 0x0011;

/// `WM_ENDSESSION`: it is ending, if the first argument is not zero.
#[cfg(any(windows, test))]
const ENDING: u32 = 0x0016;

/// `WM_CLOSE`. `taskkill` sends it to every window of the process, this one
/// included, whose own answer would be to go and stop listening.
#[cfg(any(windows, test))]
const CLOSE: u32 = 0x0010;

/// The session is ending. Never cleared: it only ends once.
static REQUESTED: AtomicBool = AtomicBool::new(false);

/// Whether the session is ending, so this process should save and exit now.
/// One atomic load.
pub fn requested() -> bool {
    REQUESTED.load(Ordering::Relaxed)
}

/// Starts watching for the end of the session. Returns whether it does:
/// `false` off Windows, or when the thread cannot start.
pub fn watch() -> bool {
    #[cfg(windows)]
    {
        std::thread::Builder::new()
            .name("strobe-session-end".to_string())
            .spawn(|| {
                if !crate::native::run_session_window() {
                    log::warn!(
                        "no window to hear a shutdown with: one would end Strobe without saving"
                    );
                }
            })
            .is_ok()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// The answer to `message`, or `None` for one that is Windows' own to handle.
#[cfg(any(windows, test))]
pub(crate) fn answer(message: u32, first: usize) -> Option<isize> {
    answer_with(message, first, &REQUESTED, LONGEST)
}

#[cfg(any(windows, test))]
fn answer_with(
    message: u32,
    first: usize,
    requested: &AtomicBool,
    longest: Duration,
) -> Option<isize> {
    match message {
        // Never in the way: what is unsaved is kept, not asked about.
        QUERY => Some(1),
        ENDING if first != 0 => {
            requested.store(true, Ordering::Relaxed);
            log::info!("the Windows session is ending: saving and closing");
            // The process may be ended once this returns. It normally ends
            // itself first, and this thread with it.
            let deadline = Instant::now() + longest;
            while Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            Some(0)
        }
        // Another program stopped the shutdown.
        ENDING | CLOSE => Some(0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_that_ends_asks_for_an_exit_and_waits_for_it() {
        let requested = AtomicBool::new(false);
        let wait = Duration::from_millis(60);
        assert_eq!(
            answer_with(QUERY, 0, &requested, wait),
            Some(1),
            "Strobe never stands in the way of a shutdown"
        );
        assert!(!requested.load(Ordering::Relaxed), "it may not come yet");
        assert_eq!(
            answer_with(ENDING, 0, &requested, wait),
            Some(0),
            "called off by another program"
        );
        assert!(!requested.load(Ordering::Relaxed), "so Strobe goes on");
        assert_eq!(
            answer_with(CLOSE, 0, &requested, wait),
            Some(0),
            "taskkill closes the app's windows, not this one"
        );
        let began = Instant::now();
        assert_eq!(answer_with(ENDING, 1, &requested, wait), Some(0), "ending");
        assert!(requested.load(Ordering::Relaxed), "the event loop is told");
        assert!(
            began.elapsed() >= wait,
            "Windows ends the process when this returns, so it waits for the exit"
        );
        assert_eq!(
            answer_with(0x000F, 1, &requested, wait),
            None,
            "a paint is not its business"
        );
        assert_eq!(answer(0x000F, 1), None, "nor through the real one");
    }
}

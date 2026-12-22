// ============================================================================
// Module:       strobe_diag::display_power
// Description:  Whether the computer's display is on, as Windows reports it,
//               who is at the session, and a mouse event that moves nothing
//               to wake a display that is off.
//
// Dependencies: crate::native (Windows' power setting notification, session
//               query and SendInput); std atomics
// ============================================================================

//! The display's power state, and waking it (D1167).
//!
//! [`crate::power::AwakeRequest`] stops a display from going off. It does not
//! turn on one that is off already, and Windows composes at a third to a half
//! of the refresh rate while it is. This module is what the app needs to act
//! on that:
//!
//! - [`DisplayWatch`] registers for `GUID_CONSOLE_DISPLAY_STATE`, which
//!   Windows sends once on registration and again on each change. Reading the
//!   state is one atomic load, so it can be asked every frame.
//! - [`session`] says whether anyone could see a wake: a locked session, one
//!   reached over Remote Desktop and one switched away from are told apart.
//! - [`nudge`] is the wake: one `SendInput` of a relative mouse move of zero,
//!   or of one step out and one back. No documented call turns a display on;
//!   an input event is what Windows itself wakes for.
//!
//! When to do so is the app's decision (`strobe_app::display_wake`). Off
//! Windows the watch says it is not available, the state is
//! [`DisplayState::Unknown`] and [`nudge`] does nothing.

use std::sync::atomic::{AtomicU8, Ordering};

/// What Windows last said about the console's display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayState {
    /// Nothing reported: not Windows, or the registration was refused.
    Unknown,
    /// Off, after the idle timeout or because something turned it off.
    Off,
    /// On.
    On,
    /// Dimmed, on the way to off. Frames still run at the full rate.
    Dimmed,
}

/// The stored form of [`DisplayState::Unknown`]. The others are Windows' own
/// numbers.
const UNKNOWN: u8 = u8::MAX;

/// The last state reported. One for the process: there is one console.
static STATE: AtomicU8 = AtomicU8::new(UNKNOWN);

/// A `GUID_CONSOLE_DISPLAY_STATE` value: 0 off, 1 on, 2 dimmed.
fn from_raw(raw: u8) -> DisplayState {
    match raw {
        0 => DisplayState::Off,
        1 => DisplayState::On,
        2 => DisplayState::Dimmed,
        _ => DisplayState::Unknown,
    }
}

/// Records a state Windows reported. Called on one of Windows' own threads.
#[cfg(windows)]
pub(crate) fn reported(raw: u8) {
    STATE.store(raw, Ordering::Relaxed);
}

/// The registration for the display's state, dropped to stop listening.
#[derive(Debug)]
pub struct DisplayWatch {
    #[cfg(windows)]
    _registration: crate::native::DisplayRegistration,
}

impl DisplayWatch {
    /// Starts listening. An `Err` says why not: refused by Windows, or not
    /// available on this platform.
    #[cfg(windows)]
    pub fn new() -> Result<Self, String> {
        crate::native::DisplayRegistration::new()
            .map(|registration| Self {
                _registration: registration,
            })
            .map_err(|code| {
                format!("Windows refused (PowerSettingRegisterNotification, error {code})")
            })
    }

    /// No such report on this platform yet.
    #[cfg(not(windows))]
    pub fn new() -> Result<Self, String> {
        Err("not available on this platform yet".to_string())
    }

    /// The display's state as last reported: an atomic load.
    pub fn state(&self) -> DisplayState {
        from_raw(STATE.load(Ordering::Relaxed))
    }
}

/// Who could see this session's picture on the computer's own display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionView {
    /// The session is on the computer's own screen, and unlocked.
    Open,
    /// The session is locked.
    Locked,
    /// The session is shown over Remote Desktop; the display is not its.
    Remote,
    /// Another user's session has the screen.
    Disconnected,
    /// Windows would not say, or this is not Windows.
    Unknown,
}

/// Asks Windows about this process's session. A call to another service, so
/// for a decision, not for every frame.
#[cfg(windows)]
pub fn session() -> SessionView {
    if crate::native::is_remote_session() {
        return SessionView::Remote;
    }
    match crate::native::session_state() {
        Some((false, _)) => SessionView::Disconnected,
        Some((true, Some(true))) => SessionView::Locked,
        Some((true, Some(false))) => SessionView::Open,
        Some((true, None)) | None => SessionView::Unknown,
    }
}

/// Unknown on this platform.
#[cfg(not(windows))]
pub fn session() -> SessionView {
    SessionView::Unknown
}

/// A mouse event that leaves the pointer where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nudge {
    /// A relative move of zero.
    Still,
    /// One step right and one step left, sent together.
    OutAndBack,
}

impl Nudge {
    /// The relative moves it is made of.
    #[cfg(any(windows, test))]
    fn moves(self) -> &'static [(i32, i32)] {
        match self {
            Self::Still => &[(0, 0)],
            Self::OutAndBack => &[(1, 0), (-1, 0)],
        }
    }
}

/// Sends `nudge` as input, which wakes a display that is off and restarts
/// the idle timer. Returns whether Windows took it.
#[cfg(windows)]
pub fn nudge(nudge: Nudge) -> bool {
    crate::native::send_mouse_moves(nudge.moves())
}

/// Does nothing on this platform.
#[cfg(not(windows))]
pub fn nudge(_nudge: Nudge) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn windows_numbers_read_as_states_and_anything_else_is_unknown() -> Result<()> {
        assert_eq!(from_raw(0), DisplayState::Off, "0 is off");
        assert_eq!(from_raw(1), DisplayState::On, "1 is on");
        assert_eq!(from_raw(2), DisplayState::Dimmed, "2 is dimmed");
        assert_eq!(from_raw(3), DisplayState::Unknown, "a new number");
        assert_eq!(from_raw(UNKNOWN), DisplayState::Unknown, "nothing yet");
        Ok(())
    }

    #[test]
    fn a_nudge_ends_where_it_began() -> Result<()> {
        for nudge in [Nudge::Still, Nudge::OutAndBack] {
            let sum = nudge
                .moves()
                .iter()
                .fold((0, 0), |at, step| (at.0 + step.0, at.1 + step.1));
            assert_eq!(sum, (0, 0), "{nudge:?} leaves the pointer in place");
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_reports_the_display_after_registration() -> Result<()> {
        let watch = DisplayWatch::new().map_err(anyhow::Error::msg)?;
        let from = std::time::Instant::now();
        while watch.state() == DisplayState::Unknown
            && from.elapsed() < std::time::Duration::from_secs(5)
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // A build machine with no display may report off; what matters is
        // that the first report comes with no change of state.
        assert_ne!(
            watch.state(),
            DisplayState::Unknown,
            "Windows sends the current state on registration"
        );
        drop(watch);
        let again = DisplayWatch::new().map_err(anyhow::Error::msg)?;
        drop(again);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_answers_about_the_session_and_takes_an_event_only_when_open() -> Result<()> {
        // Which answer depends on who runs the test: a build machine's
        // session may be disconnected. An open one takes the event.
        let view = session();
        println!("session: {view:?}");
        if view == SessionView::Open {
            assert!(nudge(Nudge::Still), "an open session takes the event");
        }
        Ok(())
    }

    #[cfg(not(windows))]
    #[test]
    fn elsewhere_it_says_it_does_nothing() -> Result<()> {
        assert!(DisplayWatch::new().is_err(), "no watch");
        assert_eq!(session(), SessionView::Unknown, "no session query");
        assert!(!nudge(Nudge::Still), "no nudge");
        Ok(())
    }
}

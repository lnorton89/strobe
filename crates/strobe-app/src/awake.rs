// ============================================================================
// Module:       strobe_app::awake
// Description:  Keeps the computer awake and the display on while a show is
//               up: fullscreen, shared, a playlist, or run from elsewhere.
//
// Dependencies: strobe-diag (power); log
// ============================================================================

//! Keeping the show awake (D556, D1167; backlog M-12).
//!
//! Windows sleeps, turns the display off or starts the screen saver after its
//! idle timeouts, and a show can run for hours with nobody touching the
//! keyboard or mouse. While a show is up, [`KeepAwake`] holds a request that
//! the system and the display stay on: Windows' `SetThreadExecutionState` with
//! `ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED` ([`strobe_diag::power`]). It lets
//! the request go when the show ends or Strobe exits, so the machine's own
//! power settings apply again.
//!
//! **A show** ([`Uses`]) is any of:
//!
//! - the output is **fullscreen**, which is how it goes on the projector;
//! - the picture is **shared** over Spout or NDI, whatever the output window
//!   does, since a mixer or OBS is showing it somewhere;
//! - a **playlist** is playing on an output that is shown, windowed too, until
//!   it ends (one that starts again at its anchor every day does not, D1179);
//! - someone runs it **from elsewhere**: a desktop controller holds the
//!   session, or a phone sent a command in the last hour ([`PHONE_HOLD`]).
//!   Neither touches this machine's keyboard or mouse, so its idle timers do
//!   not see them.
//!
//! **An output nobody can see**, hidden or minimised (D1176), is not a reason to
//! turn a display on ([`Uses::wakes_for`]), and a playlist on one is not a show.
//! A fullscreen output still holds the request while it is minimised: another
//! program or a prompt can do that in the middle of a set, and the machine must
//! not go to sleep on it.
//!
//! A scene in a window with none of these is not one, so an idle Strobe in a
//! corner lets a laptop sleep. The log says which of them holds the request.
//!
//! - **Checked once a control-window frame**, so every path is caught, and an
//!   unchanged state costs nothing.
//! - **The request belongs to the thread that made it.** It is made and
//!   released on the main thread, which runs the event loop for the whole run.
//! - **A refusal is said once.** If Windows refuses, it is logged and not
//!   asked again until the next show.
//! - **It does not turn a display on.** [`crate::display_wake`] does, while
//!   this holds the request.
//! - **Elsewhere, nothing yet.** macOS and Linux have their own mechanisms
//!   (IOKit, systemd-inhibit over D-Bus), which wait for their releases
//!   (R-08, G-07); there the request is refused once, in the log.

use std::time::{Duration, Instant};

/// How long a phone's last command counts as someone running the show. Longer
/// than any usual display timeout, and short enough that a machine left on
/// after the show goes to sleep.
pub const PHONE_HOLD: Duration = Duration::from_secs(60 * 60);

/// Whether a show is being run from another device at `now`: `desktop` is
/// whether a desktop controller holds the session, `phone` when a phone last
/// sent a command.
pub fn run_from_elsewhere(desktop: bool, phone: Option<Instant>, now: Instant) -> bool {
    desktop || phone.is_some_and(|at| now.saturating_duration_since(at) < PHONE_HOLD)
}

/// What the app is doing that could be a show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts, not the states of one thing"
)]
pub struct Uses {
    /// The output window is fullscreen, minimised or not.
    pub fullscreen: bool,
    /// The output can be seen: neither hidden nor minimised.
    pub shown: bool,
    /// A Spout or NDI sender is on.
    pub sharing: bool,
    /// A playlist is playing. It counts while the output is shown.
    pub playlist: bool,
    /// A phone or a desktop controller runs the show.
    pub elsewhere: bool,
}

impl Uses {
    /// The first reason to stay awake, or `None` when this is not a show.
    pub fn why(self) -> Option<Why> {
        if self.fullscreen {
            Some(Why::Fullscreen)
        } else if self.sharing {
            Some(Why::Sharing)
        } else if self.playlist && self.shown {
            Some(Why::Playlist)
        } else if self.elsewhere {
            Some(Why::Elsewhere)
        } else {
            None
        }
    }

    /// The first reason to turn on a display that is off, or `None`. As
    /// [`Uses::why`], but a fullscreen output that cannot be seen is none: a
    /// display would show nothing of it. A shared picture and a show run from
    /// elsewhere are, whatever the output does.
    pub fn wakes_for(self) -> Option<Why> {
        Self {
            fullscreen: self.fullscreen && self.shown,
            ..self
        }
        .why()
    }
}

/// What a held request is.
type Guard = strobe_diag::power::AwakeRequest;

/// What is holding the request, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The output window is fullscreen.
    Fullscreen,
    /// A Spout or NDI sender is on, and the output is not fullscreen.
    Sharing,
    /// A playlist is playing in a window.
    Playlist,
    /// A phone or a desktop controller runs the show.
    Elsewhere,
}

impl Why {
    /// The words the log uses.
    pub fn words(self) -> &'static str {
        match self {
            Self::Fullscreen => "the output is fullscreen",
            Self::Sharing => "the picture is shared over Spout or NDI",
            Self::Playlist => "a playlist is playing",
            Self::Elsewhere => "a phone or another computer is running the show",
        }
    }
}

/// Holds the keep-awake request while a show is up (D556, D1167).
pub struct KeepAwake<G = Guard> {
    held: Option<G>,
    /// What holds it, while it is held.
    why: Option<Why>,
    /// The last attempt was refused, so it is not tried again until the
    /// show ends and another begins.
    refused: bool,
}

impl<G> Default for KeepAwake<G> {
    fn default() -> Self {
        Self {
            held: None,
            why: None,
            refused: false,
        }
    }
}

impl<G> std::fmt::Debug for KeepAwake<G> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeepAwake")
            .field("holding", &self.held.is_some())
            .field("why", &self.why)
            .field("refused", &self.refused)
            .finish()
    }
}

impl KeepAwake {
    /// Holds the request while `uses` is a show, and lets it go otherwise.
    /// Called once a control-window frame; only a change does anything.
    pub fn follow(&mut self, uses: Uses) {
        self.sync(uses, hold);
    }
}

impl<G> KeepAwake<G> {
    /// Whether the request is held now.
    pub fn holding(&self) -> bool {
        self.held.is_some()
    }

    /// What holds the request now, if it is held.
    pub fn why(&self) -> Option<Why> {
        self.why
    }

    /// [`KeepAwake::follow`] with the request made by `request`, so a test
    /// can count the requests without asking Windows.
    pub fn sync(&mut self, uses: Uses, request: impl FnOnce() -> Result<G, String>) {
        match (uses.why(), self.held.is_some()) {
            (Some(why), false) if !self.refused => match request() {
                Ok(guard) => {
                    log::info!("keeping the computer and display awake: {}", why.words());
                    self.held = Some(guard);
                    self.why = Some(why);
                }
                Err(error) => {
                    log::warn!(
                        "could not keep the computer awake ({}): {error}",
                        why.words()
                    );
                    self.refused = true;
                }
            },
            (None, true) => {
                self.held = None;
                self.why = None;
                log::info!("nothing needs the computer awake now; it may sleep again");
            }
            (None, false) => self.refused = false,
            (Some(why), true) => {
                // One request serves every reason; only the log changes.
                if self.why != Some(why) {
                    log::info!("the computer stays awake: {}", why.words());
                    self.why = Some(why);
                }
            }
            (Some(_), false) => {}
        }
    }
}

/// Asks for the system and the display to stay on.
fn hold() -> Result<Guard, String> {
    strobe_diag::power::AwakeRequest::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use std::cell::Cell;

    const IDLE: Uses = Uses {
        fullscreen: false,
        shown: true,
        sharing: false,
        playlist: false,
        elsewhere: false,
    };
    const FULLSCREEN: Uses = Uses {
        fullscreen: true,
        ..IDLE
    };
    const SHARING: Uses = Uses {
        sharing: true,
        ..IDLE
    };
    const BOTH: Uses = Uses {
        fullscreen: true,
        ..SHARING
    };

    #[test]
    fn a_window_is_a_show_with_a_playlist_or_a_remote_and_not_by_itself() -> Result<()> {
        assert_eq!(IDLE.why(), None, "a scene in a window may sleep");
        let playlist = Uses {
            playlist: true,
            ..IDLE
        };
        assert_eq!(playlist.why(), Some(Why::Playlist), "a playlist");
        let elsewhere = Uses {
            elsewhere: true,
            ..IDLE
        };
        assert_eq!(elsewhere.why(), Some(Why::Elsewhere), "a remote");
        let mut awake = KeepAwake::<()>::default();
        awake.sync(playlist, || Ok(()));
        assert!(awake.holding(), "held for a windowed playlist");
        awake.sync(IDLE, || Ok(()));
        assert!(!awake.holding(), "let go when it ends");
        Ok(())
    }

    #[test]
    fn an_output_nobody_can_see_wakes_no_display() -> Result<()> {
        let minimised = Uses {
            shown: false,
            ..FULLSCREEN
        };
        assert_eq!(FULLSCREEN.wakes_for(), Some(Why::Fullscreen), "seen");
        assert_eq!(minimised.wakes_for(), None, "fullscreen, minimised");
        assert_eq!(
            minimised.why(),
            Some(Why::Fullscreen),
            "the machine still may not sleep in the middle of a set"
        );
        let playlist = Uses {
            shown: false,
            playlist: true,
            ..IDLE
        };
        assert_eq!(playlist.why(), None, "a playlist nobody sees: no show");
        assert_eq!(playlist.wakes_for(), None, "and no wake");
        let shared = Uses {
            sharing: true,
            ..minimised
        };
        assert_eq!(
            shared.wakes_for(),
            Some(Why::Sharing),
            "a mixer shows it, and its feed is what a display that is off slows"
        );
        let elsewhere = Uses {
            elsewhere: true,
            ..minimised
        };
        assert_eq!(elsewhere.wakes_for(), Some(Why::Elsewhere), "a phone");
        Ok(())
    }

    #[test]
    fn a_phone_counts_for_an_hour_after_its_last_command() -> Result<()> {
        let now = Instant::now();
        let later = now + PHONE_HOLD;
        assert!(!run_from_elsewhere(false, None, now), "no remote");
        assert!(run_from_elsewhere(true, None, now), "a desktop session");
        assert!(run_from_elsewhere(false, Some(now), now), "just commanded");
        assert!(
            run_from_elsewhere(false, Some(now), later - Duration::from_secs(1)),
            "within the hour"
        );
        assert!(!run_from_elsewhere(false, Some(now), later), "then not");
        Ok(())
    }

    #[test]
    fn the_request_is_held_only_while_fullscreen_and_asked_for_once() -> Result<()> {
        let asked = Cell::new(0);
        let request = || {
            asked.set(asked.get() + 1);
            Ok(())
        };
        let mut awake = KeepAwake::<()>::default();
        awake.sync(IDLE, request);
        assert!(!awake.holding(), "windowed: nothing held");
        for _ in 0..3 {
            awake.sync(FULLSCREEN, request);
        }
        assert!(awake.holding(), "fullscreen: held");
        assert_eq!(asked.get(), 1, "asked once, not once a frame");
        awake.sync(IDLE, request);
        assert!(!awake.holding(), "out of fullscreen: let go");
        awake.sync(FULLSCREEN, request);
        assert_eq!(asked.get(), 2, "asked again the next time");
        Ok(())
    }

    #[test]
    fn a_refusal_is_not_retried_until_fullscreen_comes_back() -> Result<()> {
        let asked = Cell::new(0);
        let refuse = || -> Result<(), String> {
            asked.set(asked.get() + 1);
            Err("refused".to_string())
        };
        let mut awake = KeepAwake::<()>::default();
        for _ in 0..5 {
            awake.sync(FULLSCREEN, refuse);
        }
        assert!(!awake.holding(), "nothing held after a refusal");
        assert_eq!(asked.get(), 1, "a refusal is not asked again every frame");
        awake.sync(IDLE, refuse);
        awake.sync(FULLSCREEN, refuse);
        assert_eq!(asked.get(), 2, "tried again once fullscreen comes back");
        Ok(())
    }

    #[test]
    fn sharing_with_a_windowed_output_holds_one_request() -> Result<()> {
        let asked = Cell::new(0);
        let request = || {
            asked.set(asked.get() + 1);
            Ok(())
        };
        let mut awake = KeepAwake::<()>::default();
        for _ in 0..3 {
            awake.sync(SHARING, request);
        }
        assert!(awake.holding(), "a shared, windowed output is held");
        assert_eq!(awake.why(), Some(Why::Sharing), "and says why");
        awake.sync(BOTH, request);
        assert_eq!(
            asked.get(),
            1,
            "fullscreen on top of sharing is the same request"
        );
        assert_eq!(awake.why(), Some(Why::Fullscreen), "the reason follows");
        awake.sync(SHARING, request);
        assert!(awake.holding(), "leaving fullscreen while shared keeps it");
        awake.sync(IDLE, request);
        assert!(!awake.holding(), "sharing off, windowed: let go");
        Ok(())
    }
}

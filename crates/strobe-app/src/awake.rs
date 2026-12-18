// ============================================================================
// Module:       strobe_app::awake
// Description:  Keeps the computer awake and the display on while the output
//               window is fullscreen, so a show never sleeps mid-set.
//
// Dependencies: strobe-diag (power); log
// ============================================================================

//! Keeping the show awake (D556; backlog M-12).
//!
//! Windows sleeps, turns the display off or starts the screen saver after its
//! idle timeouts, and a show can run for hours with nobody touching the
//! keyboard or mouse. While the output window is fullscreen, [`KeepAwake`]
//! holds a request that the system and the display stay on (while the picture
//! is shared with Spout or NDI too, even with the output windowed or hidden,
//! since a mixer or OBS is showing it somewhere; the log says which of the two
//! holds it): Windows'
//! `SetThreadExecutionState` with `ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED`
//! ([`strobe_diag::power`]). It lets the request go when the output
//! leaves fullscreen or Strobe exits, so the machine's own power settings
//! apply again the moment the show is not up.
//!
//! - **Fullscreen is the signal.** It is how the output goes on the
//!   projector, from the command, F11, a layout or the command line, so
//!   checking it once a control-window frame catches every path, and an
//!   unchanged state costs nothing.
//! - **The request belongs to the thread that made it.** It is made and
//!   released on the main thread, which runs the event loop for the whole run.
//! - **A refusal is said once.** If Windows refuses, it is logged and not
//!   asked again until the output next goes fullscreen.
//! - **Elsewhere, nothing yet.** macOS and Linux have their own mechanisms
//!   (IOKit, systemd-inhibit over D-Bus), which wait for their releases
//!   (R-08, G-07); there the request is refused once, in the log.

/// What a held request is.
type Guard = strobe_diag::power::AwakeRequest;

/// What is holding the request, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The output window is fullscreen.
    Fullscreen,
    /// A Spout or NDI sender is on, and the output is not fullscreen.
    Sharing,
}

impl Why {
    /// The words the log uses.
    fn words(self) -> &'static str {
        match self {
            Self::Fullscreen => "the output is fullscreen",
            Self::Sharing => "the picture is shared over Spout or NDI",
        }
    }
}

/// Holds the keep-awake request while the output is fullscreen or shared
/// (D556).
pub struct KeepAwake<G = Guard> {
    held: Option<G>,
    /// What holds it, while it is held.
    why: Option<Why>,
    /// The last attempt was refused, so it is not tried again until the
    /// output leaves fullscreen and returns.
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
    /// Holds the request while `fullscreen` or `sharing`, and lets it go
    /// otherwise. Called once a control-window frame; only a change does
    /// anything.
    pub fn follow(&mut self, fullscreen: bool, sharing: bool) {
        self.sync(fullscreen, sharing, hold);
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
    pub fn sync(
        &mut self,
        fullscreen: bool,
        sharing: bool,
        request: impl FnOnce() -> Result<G, String>,
    ) {
        let wanted = if fullscreen {
            Some(Why::Fullscreen)
        } else if sharing {
            Some(Why::Sharing)
        } else {
            None
        };
        match (wanted, self.held.is_some()) {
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
                // One request serves both reasons; only the log changes.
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

    #[test]
    fn the_request_is_held_only_while_fullscreen_and_asked_for_once() -> Result<()> {
        let asked = Cell::new(0);
        let request = || {
            asked.set(asked.get() + 1);
            Ok(())
        };
        let mut awake = KeepAwake::<()>::default();
        awake.sync(false, false, request);
        assert!(!awake.holding(), "windowed: nothing held");
        for _ in 0..3 {
            awake.sync(true, false, request);
        }
        assert!(awake.holding(), "fullscreen: held");
        assert_eq!(asked.get(), 1, "asked once, not once a frame");
        awake.sync(false, false, request);
        assert!(!awake.holding(), "out of fullscreen: let go");
        awake.sync(true, false, request);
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
            awake.sync(true, false, refuse);
        }
        assert!(!awake.holding(), "nothing held after a refusal");
        assert_eq!(asked.get(), 1, "a refusal is not asked again every frame");
        awake.sync(false, false, refuse);
        awake.sync(true, false, refuse);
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
            awake.sync(false, true, request);
        }
        assert!(awake.holding(), "a shared, windowed output is held");
        assert_eq!(awake.why(), Some(Why::Sharing), "and says why");
        awake.sync(true, true, request);
        assert_eq!(
            asked.get(),
            1,
            "fullscreen on top of sharing is the same request"
        );
        assert_eq!(awake.why(), Some(Why::Fullscreen), "the reason follows");
        awake.sync(false, true, request);
        assert!(awake.holding(), "leaving fullscreen while shared keeps it");
        awake.sync(false, false, request);
        assert!(!awake.holding(), "sharing off, windowed: let go");
        Ok(())
    }
}

// ============================================================================
// Module:       strobe_app::pointer
// Description:  Hides the mouse pointer over the output window while it is
//               fullscreen, or after two seconds without a move, so it is
//               never drawn on the audience's picture.
//
// Dependencies: winit (Window::set_cursor_visible); std::time
// ============================================================================

//! The pointer over the output (backlog M-10).
//!
//! A pointer resting where the fullscreen output opens, or dragged across to
//! the projector, is drawn on the picture the audience sees. [`Pointer`]
//! decides whether it shows:
//!
//! - **Fullscreen**: hidden, always. The output is on a projector.
//! - **Windowed**: shown while it moves, hidden after [`IDLE`] without a move,
//!   so a window left on a second screen is clean too.
//!
//! Hiding the pointer changes nothing about the events: the window still
//! delivers every move and click, and `mouse` keeps feeding the scene's
//! mouse uniforms. The rule is a pure function of the state and the clock,
//! and the window is reached through [`Surface`], so a test drives it with
//! a fake one. Only a change is sent to the window, so a frame that changes
//! nothing costs a comparison.

use std::time::{Duration, Instant};

/// How long a windowed output's pointer may rest before it is hidden.
pub const IDLE: Duration = Duration::from_secs(2);

/// What the rule needs of a window.
pub trait Surface {
    /// Shows or hides the pointer over the window.
    fn set_pointer_visible(&self, visible: bool);
}

impl Surface for winit::window::Window {
    fn set_pointer_visible(&self, visible: bool) {
        self.set_cursor_visible(visible);
    }
}

/// When the pointer last moved over the output, and what the window was
/// last told.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pointer {
    moved: Option<Instant>,
    /// What the window was last told; `None` before the first call, when the
    /// window's own default (shown) holds.
    visible: Option<bool>,
}

impl Pointer {
    /// The pointer moved over the output at `now`.
    pub fn moved(&mut self, now: Instant) {
        self.moved = Some(now);
    }

    /// Whether the pointer shows at `now`.
    pub fn shown(&self, fullscreen: bool, now: Instant) -> bool {
        if fullscreen {
            return false;
        }
        self.moved
            .is_some_and(|at| now.saturating_duration_since(at) < IDLE)
    }

    /// Applies the rule to `window`, telling it only of a change.
    pub fn follow(&mut self, window: &impl Surface, fullscreen: bool, now: Instant) {
        let shown = self.shown(fullscreen, now);
        // A window the pointer never touched is left as it opens (shown):
        // the first call only hides.
        let current = self.visible.unwrap_or(true);
        if shown != current {
            window.set_pointer_visible(shown);
        }
        self.visible = Some(shown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        told: RefCell<Vec<bool>>,
    }

    impl Surface for Fake {
        fn set_pointer_visible(&self, visible: bool) {
            self.told.borrow_mut().push(visible);
        }
    }

    #[test]
    fn fullscreen_hides_the_pointer_once_however_it_moves() -> Result<()> {
        let window = Fake::default();
        let mut pointer = Pointer::default();
        let now = Instant::now();
        pointer.follow(&window, true, now);
        pointer.moved(now);
        for step in 0..5 {
            pointer.moved(now + Duration::from_millis(step * 100));
            pointer.follow(&window, true, now + Duration::from_millis(step * 100));
        }
        assert_eq!(*window.told.borrow(), [false], "hidden once, never shown");
        Ok(())
    }

    #[test]
    fn a_windowed_pointer_hides_after_two_idle_seconds_and_returns_on_a_move() -> Result<()> {
        let window = Fake::default();
        let mut pointer = Pointer::default();
        let start = Instant::now();
        pointer.moved(start);
        pointer.follow(&window, false, start);
        assert!(
            window.told.borrow().is_empty(),
            "shown already: nothing to tell"
        );
        pointer.follow(&window, false, start + Duration::from_millis(1900));
        assert!(window.told.borrow().is_empty(), "not yet idle");
        pointer.follow(&window, false, start + IDLE);
        assert_eq!(*window.told.borrow(), [false], "hidden after two seconds");
        let later = start + Duration::from_secs(10);
        pointer.moved(later);
        pointer.follow(&window, false, later);
        assert_eq!(
            *window.told.borrow(),
            [false, true],
            "a move shows it again"
        );
        Ok(())
    }

    #[test]
    fn leaving_fullscreen_shows_a_pointer_that_moved_recently() -> Result<()> {
        let window = Fake::default();
        let mut pointer = Pointer::default();
        let now = Instant::now();
        pointer.follow(&window, true, now);
        pointer.moved(now + Duration::from_millis(100));
        pointer.follow(&window, false, now + Duration::from_millis(200));
        assert_eq!(*window.told.borrow(), [false, true], "hidden, then shown");
        Ok(())
    }
}

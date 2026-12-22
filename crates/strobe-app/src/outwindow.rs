// ============================================================================
// Module:       strobe_app::outwindow
// Description:  Whether the output window is minimised, and the size the show
//               is drawn at while it is.
//
// Dependencies: none
// ============================================================================

//! A minimised output is a hidden one (D1176).
//!
//! Windows makes a minimised window 0 by 0, or leaves an undecorated one some
//! size that means nothing, and sends it no paint. The show was drawn only when
//! the window had a size, so it stood still: its clock, its cues, the NDI and
//! Spout senders and the preview, until somebody brought the window back. A
//! fullscreen output is minimised without anyone asking, by Win+D or by another
//! program's window taking the focus.
//!
//! [`OutWindow`] keeps the last real size. While the window is minimised the
//! show runs on at that size, paced and drawn as with a hidden output, so no
//! render target is made at another size and none is thrown away, and the
//! picture is there the moment the window is back.

/// What a look at the window found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// As it was.
    None,
    /// It was minimised since the last look.
    Minimised,
    /// It is back.
    Restored,
}

/// The output window's size, and whether anyone could see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutWindow {
    size: [u32; 2],
    minimised: bool,
}

impl OutWindow {
    /// A window of `size` pixels, taken as a real size unless it has none.
    #[must_use]
    pub fn new(size: [u32; 2]) -> Self {
        /// What the output opens at.
        const FALLBACK: [u32; 2] = [960, 540];
        Self {
            size: if size.contains(&0) { FALLBACK } else { size },
            minimised: false,
        }
    }

    /// Takes the window's size and whether the system calls it minimised
    /// (`None` where it does not say).
    pub fn look(&mut self, size: [u32; 2], iconic: Option<bool>) -> Change {
        let minimised = size.contains(&0) || iconic == Some(true);
        if !minimised {
            self.size = size;
        }
        match (std::mem::replace(&mut self.minimised, minimised), minimised) {
            (false, true) => Change::Minimised,
            (true, false) => Change::Restored,
            (false, false) | (true, true) => Change::None,
        }
    }

    /// The size the show is drawn at: the window's, or its last real one.
    #[must_use]
    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// Whether the window is minimised.
    #[must_use]
    pub fn minimised(&self) -> bool {
        self.minimised
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minimised_window_keeps_its_last_real_size() {
        let mut window = OutWindow::new([1280, 720]);
        assert_eq!(window.look([1280, 720], Some(false)), Change::None, "shown");
        assert_eq!(window.look([0, 0], Some(true)), Change::Minimised, "once");
        for _ in 0..100 {
            assert_eq!(window.look([0, 0], Some(true)), Change::None, "said once");
            assert_eq!(
                window.size(),
                [1280, 720],
                "no target is ever made at another size"
            );
        }
        assert!(window.minimised(), "still down");
        assert_eq!(
            window.look([1280, 720], Some(false)),
            Change::Restored,
            "back at the size it had: nothing to resize"
        );
        assert_eq!(window.size(), [1280, 720], "the same");
    }

    #[test]
    fn a_fullscreen_window_minimised_with_a_size_left_over_is_minimised() {
        let mut window = OutWindow::new([1920, 1080]);
        assert_eq!(
            window.look([160, 28], Some(true)),
            Change::Minimised,
            "an undecorated window keeps a client area that means nothing"
        );
        assert_eq!(window.size(), [1920, 1080], "it is not taken");
        assert_eq!(
            window.look([1280, 720], Some(false)),
            Change::Restored,
            "back on another monitor"
        );
        assert_eq!(window.size(), [1280, 720], "at that one's size");
    }

    #[test]
    fn a_system_that_does_not_say_is_judged_by_the_size() {
        let mut window = OutWindow::new([0, 0]);
        assert!(!window.size().contains(&0), "never a zero size");
        assert_eq!(window.look([800, 600], None), Change::None, "a real one");
        assert_eq!(window.look([800, 0], None), Change::Minimised, "no height");
        assert_eq!(window.size(), [800, 600], "the last real one");
    }
}

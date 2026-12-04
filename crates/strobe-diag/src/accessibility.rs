// ============================================================================
// Module:       strobe_diag::accessibility
// Description:  The system's own reduced-motion setting, read once at start-up
//               for the control window to follow until the operator chooses.
//
// Dependencies: crate::native (Windows' SystemParametersInfoW)
// ============================================================================

//! What the person asked the operating system for (D715).
//!
//! [`reduced_motion`] answers whether the system asks applications for less
//! motion. Neither egui nor winit exposes it, so it is read here:
//!
//! - **Windows:** "Show animations in Windows" (Settings, Accessibility,
//!   Visual effects), `SPI_GETCLIENTAREAANIMATION`. Off means reduce.
//! - **macOS and Linux:** not read yet (`None`); the Settings switch and
//!   `STROBE_REDUCED_MOTION` still work. macOS has
//!   `accessibilityDisplayShouldReduceMotion` and GNOME
//!   `org.gnome.desktop.interface enable-animations`, for their releases.
//!
//! `None` means the system did not say, and the app treats it as full
//! motion.

/// Whether the system asks for reduced motion; `None` where this platform's
/// setting is not read or the call failed.
#[must_use]
pub fn reduced_motion() -> Option<bool> {
    #[cfg(windows)]
    {
        crate::native::client_area_animation().map(|animate| !animate)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_is_absent_where_the_setting_is_not_read() {
        let answer = reduced_motion();
        if cfg!(windows) {
            // Any answer is right on Windows: it is the machine's setting.
            // Asking twice gives the same one.
            assert_eq!(
                answer,
                reduced_motion(),
                "the setting changed between two reads"
            );
        } else {
            assert_eq!(answer, None, "no other platform's setting is read yet");
        }
    }
}

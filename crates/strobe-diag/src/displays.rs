// ============================================================================
// Module:       strobe_diag::displays
// Description:  The display list as one log line, and a note of when it
//               changes, so a session log says what screens the show had.
//
// Dependencies: std, log
// ============================================================================

//! The displays, for the session log and `--diagnose` (R-16).
//!
//! A black output on a projector is often a display fact: the screen that
//! unplugged, the scale factor Windows applied, a refresh rate that is not
//! the one the frame budget assumed. [`describe`] renders the list as one
//! `displays:` line and [`log_changes`] logs it at start and again whenever it
//! differs from the last one logged. The app hands over what winit reports;
//! this module owns the wording and the change test, so both can be tested
//! with no window.

use std::sync::{Mutex, PoisonError};

/// One display as the windowing system reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    /// The system's name for it, if it has one.
    pub name: Option<String>,
    /// Size in pixels.
    pub size: [u32; 2],
    /// Top-left corner in the virtual desktop.
    pub position: [i32; 2],
    /// Refresh rate in millihertz, if reported.
    pub refresh_millihertz: Option<u32>,
    /// The scale factor the system applies (1.0 is 100 percent).
    pub scale: f64,
}

impl Display {
    /// `Name 1920x1080@60.00Hz x1.25 at (0,0)`.
    #[must_use]
    pub fn describe(&self) -> String {
        let rate = self.refresh_millihertz.map_or(String::new(), |milli| {
            format!("@{:.2}Hz", f64::from(milli) / 1000.0)
        });
        format!(
            "{} {}x{}{rate} x{:.2} at ({},{})",
            self.name.as_deref().unwrap_or("Display"),
            self.size[0],
            self.size[1],
            self.scale,
            self.position[0],
            self.position[1]
        )
    }
}

/// The whole list as the text after `displays:`: a count, then each
/// display, in the order the system gave.
#[must_use]
pub fn describe(displays: &[Display]) -> String {
    if displays.is_empty() {
        return "none reported".to_string();
    }
    let each: Vec<String> = displays.iter().map(Display::describe).collect();
    format!("{}: {}", displays.len(), each.join("; "))
}

/// What the last [`log_changes`] logged.
static LAST: Mutex<Option<String>> = Mutex::new(None);

/// Logs `displays: <list>` when the list differs from the last one logged
/// (the first call always logs). Returns the logged text, or `None` when
/// nothing changed. Cheap enough to call on every monitor refresh.
pub fn log_changes(displays: &[Display]) -> Option<String> {
    let text = changed(&LAST, displays)?;
    log::info!("displays: {text}");
    Some(text)
}

/// The change test, against `last` so a test uses its own.
fn changed(last: &Mutex<Option<String>>, displays: &[Display]) -> Option<String> {
    let text = describe(displays);
    let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
    if last.as_deref() == Some(text.as_str()) {
        return None;
    }
    *last = Some(text.clone());
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn panel(scale: f64) -> Display {
        Display {
            name: Some("\\\\.\\DISPLAY1".to_string()),
            size: [1920, 1080],
            position: [0, 0],
            refresh_millihertz: Some(59_940),
            scale,
        }
    }

    #[test]
    fn a_display_says_its_size_rate_scale_and_place() -> Result<()> {
        assert_eq!(
            panel(1.25).describe(),
            "\\\\.\\DISPLAY1 1920x1080@59.94Hz x1.25 at (0,0)",
            "one display"
        );
        let bare = Display {
            name: None,
            refresh_millihertz: None,
            ..panel(1.0)
        };
        assert_eq!(
            bare.describe(),
            "Display 1920x1080 x1.00 at (0,0)",
            "no name and no rate"
        );
        Ok(())
    }

    #[test]
    fn the_list_is_counted_and_an_empty_one_says_so() -> Result<()> {
        assert_eq!(describe(&[]), "none reported", "no displays");
        let text = describe(&[panel(1.0), panel(2.0)]);
        assert!(text.starts_with("2: "), "counted: {text}");
        assert!(text.contains("; "), "separated: {text}");
        Ok(())
    }

    #[test]
    fn only_a_changed_list_is_logged_again() -> Result<()> {
        let last = Mutex::new(None);
        assert!(changed(&last, &[panel(1.0)]).is_some(), "the first is news");
        assert!(changed(&last, &[panel(1.0)]).is_none(), "the same is not");
        assert!(
            changed(&last, &[panel(1.5)]).is_some(),
            "a scale-factor change is"
        );
        assert!(
            changed(&last, &[panel(1.5), panel(1.0)]).is_some(),
            "a second display is"
        );
        Ok(())
    }
}

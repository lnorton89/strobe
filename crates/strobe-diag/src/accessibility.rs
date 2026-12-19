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
//! - **macOS:** `defaults read com.apple.universalaccess reduceMotion`
//!   (System Settings, Accessibility, Display, Reduce motion); `1` reduces.
//! - **Linux:** `gsettings get org.gnome.desktop.interface enable-animations`
//!   (GNOME and the desktops that follow it); `false` reduces.
//!
//! The two are read by running the system's own tool, once at start-up, with
//! a short deadline so a missing or stuck tool costs the start nothing (D986).
//! The parsing is separate and tested on every host; the commands themselves
//! have been run only where the host is that system.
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
    #[cfg(target_os = "macos")]
    {
        run_with_deadline(
            "defaults",
            &["read", "com.apple.universalaccess", "reduceMotion"],
        )
        .and_then(|out| parse_macos(&out))
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        run_with_deadline(
            "gsettings",
            &["get", "org.gnome.desktop.interface", "enable-animations"],
        )
        .and_then(|out| parse_gsettings(&out))
    }
}

/// `defaults read ... reduceMotion` prints `1` or `0`; a missing key makes
/// the tool fail, which is no output and so no answer.
#[cfg(any(target_os = "macos", test))]
fn parse_macos(out: &str) -> Option<bool> {
    match out.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

/// `gsettings get ... enable-animations` prints `true` or `false`; animations
/// off means reduced motion.
#[cfg(any(all(not(windows), not(target_os = "macos")), test))]
fn parse_gsettings(out: &str) -> Option<bool> {
    match out.trim() {
        "true" => Some(false),
        "false" => Some(true),
        _ => None,
    }
}

/// Runs a tool and returns its stdout if it exits cleanly within the
/// deadline; the tool is left to finish on its own thread otherwise.
#[cfg(not(windows))]
fn run_with_deadline(program: &str, args: &[&str]) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let program = program.to_owned();
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    std::thread::Builder::new()
        .name("reduced-motion-probe".into())
        .spawn(move || {
            let out = std::process::Command::new(program)
                .args(args)
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8(o.stdout).ok());
            // The receiver may have given up; nothing to do then.
            drop(tx.send(out));
        })
        .ok()?;
    rx.recv_timeout(std::time::Duration::from_millis(500))
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_answers_the_same_twice() {
        if cfg!(windows) {
            // Any answer is right on Windows: it is the machine's setting.
            assert_eq!(
                reduced_motion(),
                reduced_motion(),
                "the setting changed between two reads"
            );
        }
    }

    #[test]
    fn macos_output_reads_one_as_reduce() {
        assert_eq!(parse_macos("1\n"), Some(true), "1 is reduce");
        assert_eq!(parse_macos("0\n"), Some(false), "0 is full motion");
        assert_eq!(parse_macos(""), None, "no output is no answer");
        assert_eq!(parse_macos("yes"), None, "unknown text is no answer");
    }

    #[test]
    fn gsettings_animations_off_is_reduce() {
        assert_eq!(parse_gsettings("false\n"), Some(true), "off reduces");
        assert_eq!(parse_gsettings("true\n"), Some(false), "on is full motion");
        assert_eq!(parse_gsettings("'x'"), None, "unknown text is no answer");
    }
}

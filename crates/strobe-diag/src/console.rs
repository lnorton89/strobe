// ============================================================================
// Module:       strobe_diag::console
// Description:  Console access and Ctrl+C for the release build, which is a
//               Windows GUI application with no console of its own.
//
// Dependencies: crate::native (Windows' console calls)
// ============================================================================

//! Ctrl+C for a program with no console (D1055).
//!
//! The Windows release build is a GUI-subsystem executable, so that starting
//! it never opens a console window. The price is that a console program's
//! two habits do not come free: it has no console to print to, and it is
//! sent no control event, because Windows delivers Ctrl+C and Ctrl+Break only
//! to the processes attached to the console they were typed in.
//!
//! [`prepare_for_interrupt`] is for a command-line mode that wants both
//! (`--watch-perf`); [`attach_for_output`] is the same without the handler,
//! for the modes that print and exit (`--help`, `--diagnose`, the list
//! flags). It joins the console of the process that started this
//! one (`AttachConsole(ATTACH_PARENT_PROCESS)`), gives standard output and
//! standard error that console when they were not redirected (a redirect
//! to a file or pipe is kept as the shell set it), and installs a
//! handler that sets [`stop_flag`]. A mode that never calls it starts
//! exactly as before: no console, no window.
//!
//! What it cannot do: a process started from Explorer, a scheduled task or a
//! service has no parent console, so there is nothing to type Ctrl+C in.
//! [`Prepared::console`] says which case this is. A shell that does not wait
//! for a GUI program (`cmd`, PowerShell) hands its prompt back at once, but
//! Ctrl+C typed on that console still reaches every process attached to it,
//! this one included.
//!
//! Off Windows nothing is needed: SIGINT ends the process, and the CSV file
//! is flushed at every row.

use std::sync::atomic::AtomicBool;

/// Set by a Ctrl+C or Ctrl+Break; polled by the loop that wants to stop.
static STOP: AtomicBool = AtomicBool::new(false);

/// The flag a console control event sets.
#[must_use]
pub fn stop_flag() -> &'static AtomicBool {
    &STOP
}

/// What [`prepare_for_interrupt`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prepared {
    /// This process is on a console, so Ctrl+C typed there reaches it.
    /// `false` when it was started without one (from Explorer, a scheduled
    /// task or a service): no key can stop it, only `--perf-seconds` or the
    /// task manager.
    pub console: bool,
}

/// Hands a console control event to the stop flag. `true` when it was one
/// this program stops for (Ctrl+C and Ctrl+Break), so Windows does not run
/// the default handler that ends the process on the spot.
#[cfg(windows)]
pub(crate) fn control_event(kind: u32) -> bool {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};
    if kind == CTRL_C_EVENT || kind == CTRL_BREAK_EVENT {
        STOP.store(true, std::sync::atomic::Ordering::SeqCst);
        true
    } else {
        false
    }
}

/// [`attach_for_output`] and the Ctrl+C handler, for a mode that runs on.
#[cfg(windows)]
pub fn prepare_for_interrupt() -> Prepared {
    let prepared = attach_for_output();
    // Harmless with no console, so installed in every case.
    let _installed = crate::native::add_console_control_handler();
    prepared
}

/// Joins the parent's console if there is one and points unredirected
/// standard output and error at it, for a mode that prints text and exits
/// (`--help`, `--diagnose`, the list flags). A redirect to a file or pipe is
/// kept; with no parent console nothing changes.
#[cfg(windows)]
pub fn attach_for_output() -> Prepared {
    // A debug build is a console program and already has one; the release
    // build has none until it joins its parent's.
    let already = crate::native::has_console();
    // Attaching resets the standard handles to the console's, even ones the
    // shell had redirected to a file or a pipe, so note them first.
    let (output, error) = (std_handle(true), std_handle(false));
    let console = already || crate::native::attach_parent_console();
    if console {
        keep_or_open(true, output);
        keep_or_open(false, error);
    }
    Prepared { console }
}

/// The handle behind standard output (or error), or `None` when there is
/// none (null, or `INVALID_HANDLE_VALUE`).
#[cfg(windows)]
fn std_handle(output: bool) -> Option<std::os::windows::io::RawHandle> {
    use std::os::windows::io::AsRawHandle as _;
    let handle = if output {
        std::io::stdout().as_raw_handle()
    } else {
        std::io::stderr().as_raw_handle()
    };
    (!handle.is_null() && handle as isize != -1).then_some(handle)
}

/// Puts back the handle standard output (or error) had before the console
/// was attached, so a redirect still goes where the shell sent it; with
/// none, opens `CONOUT$` so what is printed shows on the console.
#[cfg(windows)]
fn keep_or_open(output: bool, before: Option<std::os::windows::io::RawHandle>) {
    use std::os::windows::io::IntoRawHandle as _;
    if let Some(handle) = before {
        let _restored = crate::native::set_std_handle(output, handle);
        return;
    }
    let Ok(console) = std::fs::OpenOptions::new().write(true).open("CONOUT$") else {
        return;
    };
    // Leaked on purpose: the handle must outlive every later write.
    let _bound = crate::native::set_std_handle(output, console.into_raw_handle());
}

/// Off Windows SIGINT's default ends the process, which loses nothing.
#[cfg(not(windows))]
pub fn prepare_for_interrupt() -> Prepared {
    Prepared { console: true }
}

/// Off Windows a program always has its terminal.
#[cfg(not(windows))]
pub fn attach_for_output() -> Prepared {
    Prepared { console: true }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT};

    #[test]
    fn ctrl_c_and_ctrl_break_set_the_flag_and_nothing_else_does() -> anyhow::Result<()> {
        STOP.store(false, Ordering::SeqCst);
        assert!(
            !control_event(CTRL_CLOSE_EVENT),
            "a closed console is left to Windows"
        );
        assert!(!STOP.load(Ordering::SeqCst), "close did not set the flag");
        assert!(control_event(CTRL_C_EVENT), "Ctrl+C is handled");
        assert!(STOP.load(Ordering::SeqCst), "Ctrl+C set the flag");
        STOP.store(false, Ordering::SeqCst);
        assert!(control_event(CTRL_BREAK_EVENT), "Ctrl+Break is handled");
        assert!(STOP.load(Ordering::SeqCst), "Ctrl+Break set the flag");
        STOP.store(false, Ordering::SeqCst);
        Ok(())
    }
}

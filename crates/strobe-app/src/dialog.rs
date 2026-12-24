// ============================================================================
// Module:       strobe_app::dialog
// Description:  Telling a person about a failure when the release build has
//               no console: a message box, and the text of a crash notice.
//
// Dependencies: strobe-diag (CrashNotice); std::process (PowerShell)
// ============================================================================

//! Failure dialogs.
//!
//! The release build is a Windows GUI application with no console of its own
//! (a mode run from a shell joins the shell's, D1055), so a failure that only
//! reaches stderr is invisible when started any other way. Every message a person
//! must see goes through [`show_error`]: the startup-failure path, and the
//! notifier that `strobe-diag` calls after a panic or a native crash.
//!
//! The box is raised through PowerShell rather than a Win32 call, because
//! `unsafe` is confined to the GL boundary (and one call in `strobe-diag`).
//! On other platforms there is a terminal, so the message is only logged.
//!
//! A modal box nobody can see blocks the process for ever. On the projector
//! mini-PC (M2), Strobe launched from a Windows service ran in session 0,
//! whose desktop is never shown: a failed start raised a box there and the
//! process never exited. So the box is skipped, and the text only logged,
//! when the run is unattended (`--screenshot`, [`set_unattended`]) or when
//! the process is not in an interactive session (checked by PowerShell's
//! `[Environment]::UserInteractive`, which is false in a service).

use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set when nobody is watching this run, so no box is raised.
static UNATTENDED: AtomicBool = AtomicBool::new(false);

/// Marks this run as unattended: failures are logged, never shown in a box
/// that would wait for a click. Call it before
/// `strobe_diag::crash::start_monitor`: the crash monitor is a second
/// process, and it learns this when it is started.
pub fn set_unattended() {
    UNATTENDED.store(true, Ordering::Relaxed);
    strobe_diag::notify::set_unattended();
}
use strobe_diag::notify::{CrashKind, CrashNotice};

/// The words of a crash dialog: what happened, then where the evidence is.
pub fn crash_text(notice: &CrashNotice) -> String {
    let what = match notice.kind {
        CrashKind::Panic => "Strobe hit an internal error and has stopped.",
        CrashKind::Native => "Strobe crashed (most often a graphics driver fault).",
        CrashKind::Frozen => {
            return format!(
                "The show has stopped and Strobe cannot bring it back by itself.\n\n{}",
                notice.summary
            );
        }
    };
    let mut text = format!("{what}\n\n{}", notice.summary);
    let mut file = |label: &str, path: Option<&Path>| {
        if let Some(path) = path {
            let _ = write!(text, "\n{label}: {}", path.display());
        }
    };
    file("Report", notice.report.as_deref());
    file("Minidump", notice.dump.as_deref());
    text.push_str("\n\nPlease attach these files when you report the problem.");
    text
}

/// Shows `text` in a modal error box titled "Strobe" and waits for it to be
/// dismissed. Only logs it off Windows, in an unattended run, and in a
/// session with no visible desktop.
pub fn show_error(text: &str) {
    if UNATTENDED.load(Ordering::Relaxed) || !cfg!(target_os = "windows") {
        log::error!("{text}");
        return;
    }
    match message_box(text, Icon::Error).and_then(|mut child| child.wait()) {
        Ok(_) => {}
        Err(error) => log::error!("could not show the error dialog: {error}"),
    }
}

/// Shows `text` in an information box titled "Strobe" and returns at once,
/// leaving the box up after this process exits. For news that is not a
/// failure and needs no answer, such as where `--diagnose` saved its report:
/// waiting there looked like a hung process to anyone who could not see the
/// box, because it belongs to PowerShell, not to `strobe.exe` (T480 Task
/// 50). Only logs it where [`show_error`] would.
pub fn show_notice(text: &str) {
    if UNATTENDED.load(Ordering::Relaxed) || !cfg!(target_os = "windows") {
        log::info!("{text}");
        return;
    }
    // Not waited on, on purpose: the box outlives this process, and the OS
    // reaps PowerShell when it is dismissed.
    if let Err(error) = message_box(text, Icon::Information) {
        log::warn!("could not show the notice: {error}");
    }
}

/// Whether this process's standard output goes somewhere: a console, a
/// pipe or a file. A release `strobe.exe` is a GUI program, so started from
/// Explorer, a shortcut or a plain `cmd` prompt it has no output handle, and
/// what it prints is lost. Redirected or piped (a script, `cargo xtask rc`),
/// it has one, and the printed text is the answer.
///
/// [`show_notice`]'s box is for the first case only. Raised in the second,
/// it outlived the process holding the caller's pipe, which inherited it.
/// Nobody saw it in a harness run, so the pipe never closed and the harness
/// "hung" after passing (LIGHTNING and T480, 2026-11-05, D551).
#[cfg(windows)]
pub fn stdout_is_read() -> bool {
    use std::os::windows::io::AsRawHandle as _;
    handle_is_set(std::io::stdout().as_raw_handle())
}

/// [`stdout_is_read`] for standard error, which an argument error and a
/// failed `--make-remote-trust` print to.
#[cfg(windows)]
pub fn stderr_is_read() -> bool {
    use std::os::windows::io::AsRawHandle as _;
    handle_is_set(std::io::stderr().as_raw_handle())
}

/// Why a failure to start raises no box, or `None` when it does (D1216).
///
/// A box is how a person finds out, whether they double-clicked, typed the
/// command in a shell (where the message is printed as well) or wrote the
/// venue's launcher. The one case without a person is standard error sent to
/// a file or a pipe: a program started this run and reads the message there,
/// and a box nobody sees would keep that program's pipe open (D551).
pub fn start_failure_is_only_printed() -> Option<&'static str> {
    use std::io::IsTerminal as _;
    let read = stderr_is_read();
    printed_only(read, std::io::stderr().is_terminal()).or_else(|| {
        // A debug build is a console program run by a developer, who has
        // the message on that console.
        (cfg!(debug_assertions) && read).then_some("a debug build, whose console has the message")
    })
}

/// [`start_failure_is_only_printed`], from whether standard error goes
/// anywhere and whether that is a terminal.
fn printed_only(read: bool, terminal: bool) -> Option<&'static str> {
    (read && !terminal).then_some(
        "standard error goes to a file or a pipe, so the program that started this run has the message",
    )
}

/// `GetStdHandle` gives null when there is none, and `INVALID_HANDLE_VALUE`
/// (-1) when it failed.
#[cfg(windows)]
fn handle_is_set(handle: std::os::windows::io::RawHandle) -> bool {
    !handle.is_null() && handle as isize != -1
}

/// Off Windows there is always a terminal or a pipe to print to.
#[cfg(not(windows))]
pub fn stdout_is_read() -> bool {
    true
}

/// Off Windows there is always a terminal or a pipe to print to.
#[cfg(not(windows))]
pub fn stderr_is_read() -> bool {
    true
}

/// The icon a box shows, as `System.Windows.MessageBoxImage` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Icon {
    /// A failure.
    Error,
    /// News that is not a failure.
    Information,
}

/// The PowerShell that raises a box with `icon` showing `$env:STROBE_ERROR`.
/// A service's session has no desktop anyone sees, so there it exits at once
/// rather than raise a box that cannot be dismissed.
fn box_script(icon: Icon) -> String {
    let icon = match icon {
        Icon::Error => "Error",
        Icon::Information => "Information",
    };
    format!(
        "if (-not [Environment]::UserInteractive) {{ exit 0 }}; \
         Add-Type -AssemblyName PresentationFramework; \
         [void][System.Windows.MessageBox]::Show($env:STROBE_ERROR, 'Strobe', 'OK', '{icon}')"
    )
}

/// Starts the hidden PowerShell that raises the box.
fn message_box(text: &str, icon: Icon) -> std::io::Result<std::process::Child> {
    box_command(text, icon).spawn()
}

/// The PowerShell that raises the box. Its console window is never made: it
/// flashed over the show, and over a crash notice's box (D1290).
fn box_command(text: &str, icon: Icon) -> std::process::Command {
    let mut command = std::process::Command::new("powershell");
    command
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command"])
        .arg(box_script(icon))
        // An environment value cannot hold a NUL; one in a driver's message
        // would have cost the whole box.
        .env("STROBE_ERROR", text.replace('\0', " "));
    strobe_diag::process::no_console(&mut command);
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use std::path::PathBuf;

    #[test]
    fn a_console_program_is_never_started_with_a_window() {
        // What a flash is cannot be asked of a `Command`, so the source is.
        for (file, text) in [
            ("dialog.rs", include_str!("dialog.rs")),
            ("diagnose.rs", include_str!("diagnose.rs")),
        ] {
            let code = text.split("mod tests {").next().unwrap_or_default();
            let console = ["powershell", "taskkill"];
            let started: usize = console
                .iter()
                .map(|name| code.matches(&format!("Command::new(\"{name}\")")).count())
                .sum();
            assert_eq!(started, 1, "{file}: the one this looks for");
            assert_eq!(
                code.matches("process::no_console(").count(),
                started,
                "{file}: each goes through no_console, or it flashes over the show (D1290)"
            );
        }
    }

    #[test]
    fn a_failed_start_raises_its_box_unless_a_program_reads_the_message() {
        assert_eq!(
            printed_only(false, false),
            None,
            "no output at all (a shortcut, Explorer): the box"
        );
        assert_eq!(
            printed_only(true, true),
            None,
            "a shell's console: printed there, and the box as well"
        );
        assert!(
            printed_only(true, false).is_some_and(|why| why.contains("pipe")),
            "a file or a pipe: a program reads it, and the reason says so"
        );
    }

    #[test]
    fn a_crash_notice_names_what_happened_and_where_the_files_are() -> Result<()> {
        let text = crash_text(&CrashNotice {
            kind: CrashKind::Native,
            summary: "access violation".to_string(),
            report: Some(PathBuf::from("crashes/crash-1.txt")),
            dump: Some(PathBuf::from("crashes/crash-1.dmp")),
        });
        for needle in [
            "driver",
            "access violation",
            "crash-1.txt",
            "crash-1.dmp",
            "attach",
        ] {
            assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
        }
        Ok(())
    }

    #[test]
    fn a_frozen_show_is_said_plainly_and_asks_for_no_files() {
        let text = crash_text(&CrashNotice {
            kind: CrashKind::Frozen,
            summary: "Close Strobe from the Task Manager and start it again.".to_string(),
            report: None,
            dump: None,
        });
        assert!(
            text.contains("cannot bring it back") && text.contains("Task Manager"),
            "what happened and what to do:\n{text}"
        );
        assert!(!text.contains("attach"), "there is no file:\n{text}");
    }

    #[test]
    fn a_panic_without_a_dump_omits_the_dump_line() -> Result<()> {
        let text = crash_text(&CrashNotice {
            kind: CrashKind::Panic,
            summary: "boom".to_string(),
            report: None,
            dump: None,
        });
        assert!(!text.contains("Minidump"), "no dump line expected:\n{text}");
        assert!(text.contains("internal error"), "panic wording:\n{text}");
        Ok(())
    }

    #[test]
    fn a_test_run_has_an_output_someone_reads() {
        // The test harness captures stdout, as `cargo xtask rc` reads
        // `--diagnose`'s: no box is raised for a run like this (D551).
        assert!(
            stdout_is_read(),
            "a captured stdout must count as read, or --diagnose raises a box nobody sees"
        );
    }

    #[test]
    fn a_notice_is_information_and_a_failure_is_an_error() {
        let notice = box_script(Icon::Information);
        let error = box_script(Icon::Error);
        assert!(
            notice.ends_with("'OK', 'Information')"),
            "a notice is not styled as a failure:\n{notice}"
        );
        assert!(
            error.ends_with("'OK', 'Error')"),
            "a failure keeps its error icon:\n{error}"
        );
        for script in [&notice, &error] {
            assert!(
                script.starts_with("if (-not [Environment]::UserInteractive) { exit 0 };"),
                "no box in a session nobody sees (M2):\n{script}"
            );
        }
    }
}

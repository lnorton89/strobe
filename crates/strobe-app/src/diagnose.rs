// ============================================================================
// Module:       strobe_app::diagnose
// Description:  `strobe --diagnose`: the system report plus whatever GL (and
//               later audio) facts can be found without opening a window.
//
// Dependencies: strobe-diag (diag, context, paths); strobe-gfx (Headless);
//               sha2, serde_json (the ANGLE pin, scripts/native-deps.json)
// ============================================================================

//! The `--diagnose` report.
//!
//! `strobe-diag` knows the machine and the build; only the app knows the
//! graphics stack and the audio devices, so they are probed here and passed
//! in as the report's "Session" section.
//!
//! GL is probed with a **headless** context (an EGL device display, no
//! window), desktop 3.3 core first and then GLES 3.0, which answers "does
//! this machine have a GL driver at all, and which one"; it cannot see a
//! WGL-only driver on Windows. A native window probe would, but winit makes
//! one event loop per process and the ANGLE probe below needs it, so it is
//! not here yet (backlog R-14), nor are MIDI ports and the monitor list. The
//! audio inputs follow, under a deadline.
//!
//! The report is built **one probe at a time** and the file is written
//! before the first probe and after each ([`report_in_steps`]): a driver
//! call that hangs or kills the process leaves a file whose last row names
//! the probe that did not finish.
//!
//! The release build has no console on Windows, so the report is also saved
//! as `diagnose.txt` beside the logs and its location is shown in a dialog.
//! The report before it is kept as `diagnose.previous.txt`, so two runs can
//! be compared and a second run never loses the first (R-09).

use crate::dialog;
use sha2::Digest as _;
use std::path::{Path, PathBuf};
use strobe_diag::context::{GL_BACKEND, GL_RENDERER, GL_VENDOR, GL_VERSION};
use strobe_diag::{diag, paths};
use strobe_gfx::offscreen::{self, ContextMode, Request};
use strobe_gfx::{Api, Backend, GlChoice, Headless};

/// The command-line flags that make a run a helper, not the show, and the
/// name each gives its log (R-15). Helpers: they open no show, so their
/// logs must not rotate the show's away.
const HELPER_FLAGS: [(&str, &str); 8] = [
    ("--screenshot", "screenshot"),
    ("--diagnose", "diagnose"),
    ("--watch-perf", "watch-perf"),
    ("--list-cameras", "list"),
    ("--list-spout", "list"),
    ("--list-ndi", "list"),
    ("--generate-controls", "generate"),
    ("--make-remote-trust", "trust"),
];

/// What a process with these arguments is: a helper run when one of
/// [`HELPER_FLAGS`] is among them (alone or as `--flag=value`), else the
/// show. A plain scan, because the logger must start before the arguments
/// are parsed so that a parse failure is logged.
pub fn role_of<I>(args: I) -> strobe_diag::Role
where
    I: IntoIterator,
    I::Item: AsRef<std::ffi::OsStr>,
{
    for arg in args {
        let Some(arg) = arg.as_ref().to_str() else {
            continue;
        };
        let flag = arg.split_once('=').map_or(arg, |(flag, _)| flag);
        if let Some((_, role)) = HELPER_FLAGS.iter().find(|(known, _)| *known == flag) {
            return strobe_diag::Role::Helper(role);
        }
    }
    strobe_diag::Role::Show
}

/// The GL facts a headless probe can find, as report rows.
pub fn gl_rows() -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut failures = Vec::new();
    for (api, label) in [
        (Api::DesktopCore33, "headless EGL, desktop 3.3 core"),
        (Api::Gles30, "headless EGL, OpenGL ES 3.0"),
    ] {
        match Headless::new(api) {
            Ok(context) => {
                let info = context.gl().info();
                rows.push((GL_BACKEND.to_string(), label.to_string()));
                rows.push((GL_VENDOR.to_string(), info.vendor));
                rows.push((GL_RENDERER.to_string(), info.renderer));
                rows.push((GL_VERSION.to_string(), info.version));
                return rows;
            }
            Err(error) => failures.push(format!("{label}: {error}")),
        }
    }
    rows.push((
        "gl.probe".to_string(),
        format!("no headless context ({})", failures.join("; ")),
    ));
    rows.push((
        "gl.note".to_string(),
        "a windowed driver (WGL) can still work; see the session log".to_string(),
    ));
    rows
}

/// Where the saved report goes.
pub fn report_path() -> PathBuf {
    paths::base_dir().join("diagnose.txt")
}

/// The report before this one, beside it. One is kept, so a second run (a
/// dev build after a release build, or a run after a fix) does not lose the
/// first, and the folder never holds more than two (T480 Task 50, R-09).
fn previous_path(path: &Path) -> PathBuf {
    path.with_file_name("diagnose.previous.txt")
}

/// Saves `text` at `path`, first moving a report already there to
/// [`previous_path`], replacing the one before it.
#[cfg(test)]
fn save(path: &Path, text: &str) -> std::io::Result<()> {
    save_step(path, text, true)
}

/// `save`, moving the old report aside only when `rotate`: the steps of
/// one run write the same file over and over, and only the first of them
/// has a previous run's report to keep.
fn save_step(path: &Path, text: &str, rotate: bool) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if rotate && path.exists() {
        let previous = previous_path(path);
        // `rename` does not replace an existing file on every Windows
        // filesystem, so the older copy goes first. Absent is fine.
        match std::fs::remove_file(&previous) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        std::fs::rename(path, &previous)?;
    }
    std::fs::write(path, text)
}

/// Report rows, `(name, value)`.
type Rows = Vec<(String, String)>;

/// One probe of the report: a name for its in-flight row and what finds
/// the rows.
pub struct Step<'a> {
    /// What the probe is called in its "did not finish" row.
    pub name: &'a str,
    /// Finds the rows.
    pub probe: Box<dyn FnOnce() -> Rows + 'a>,
}

/// Builds the report one probe at a time, handing the text so far to
/// `saved` before the first probe and around each one (R-14). A probe that
/// hangs or kills the process (a bad driver, a stuck device enumeration)
/// leaves the file written with the system section and a
/// `probe.<name>: started, did not finish` row for it, instead of nothing.
/// Returns the finished report.
pub fn report_in_steps(steps: Vec<Step<'_>>, mut saved: impl FnMut(&str)) -> String {
    let mut rows: Rows = Vec::new();
    saved(&diag::system_report(&rows));
    for step in steps {
        rows.push((
            format!("probe.{}", step.name),
            "started, did not finish: a hang or crash in this probe".to_string(),
        ));
        saved(&diag::system_report(&rows));
        let found = (step.probe)();
        rows.pop();
        rows.extend(found);
        saved(&diag::system_report(&rows));
    }
    diag::system_report(&rows)
}

/// The report's probes: GL (headless), the audio
/// inputs (under a deadline), and on Windows the ANGLE and Spout DLLs beside the program and
/// the ANGLE that actually loads.
pub fn steps() -> Vec<Step<'static>> {
    let mut steps = vec![
        Step {
            name: "gl-headless",
            probe: Box::new(gl_rows),
        },
        Step {
            name: "audio",
            probe: Box::new(|| within(AUDIO_DEADLINE, "audio.inputs", audio_rows)),
        },
    ];
    if cfg!(windows)
        && let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        let beside = dir.clone();
        steps.push(Step {
            name: "dlls",
            probe: Box::new(move || {
                vec![
                    ("angle".to_string(), angle_status(&beside)),
                    ("spout".to_string(), spout_status(&beside)),
                ]
            }),
        });
        steps.push(Step {
            name: "angle-loaded",
            probe: Box::new(|| vec![("angle.loaded".to_string(), angle_loaded())]),
        });
    }
    steps
}

/// Builds the whole report without saving it in between.
pub fn report() -> String {
    report_in_steps(steps(), |_| {})
}

/// How long listing the audio devices may take: a machine with no audio
/// service can hold the enumeration indefinitely, and `--diagnose` must exit.
const AUDIO_DEADLINE: std::time::Duration = std::time::Duration::from_secs(8);

/// Runs `work` on a thread and waits up to `deadline`; a probe that is still
/// running then becomes a `timed out` row under `name` and the thread is left
/// behind (the process ends without it).
fn within(
    deadline: std::time::Duration,
    name: &str,
    work: impl FnOnce() -> Rows + Send + 'static,
) -> Rows {
    let (sender, receiver) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("strobe-diagnose-probe".to_string())
        .spawn(move || {
            // The receiver is gone when the deadline passed; nobody waits.
            sender.send(work()).ok();
        });
    if let Err(error) = spawned {
        return vec![(name.to_string(), format!("no probe thread ({error})"))];
    }
    receiver.recv_timeout(deadline).unwrap_or_else(|_| {
        vec![(
            name.to_string(),
            format!("timed out after {} s", deadline.as_secs()),
        )]
    })
}

/// The audio inputs, as the capture would list them.
fn audio_rows() -> Rows {
    match strobe_audio::capture::list_devices() {
        Ok(devices) if devices.is_empty() => {
            vec![("audio.inputs".to_string(), "none found".to_string())]
        }
        Ok(devices) => devices
            .iter()
            .map(|device| {
                (
                    "audio.input".to_string(),
                    format!(
                        "{}{}",
                        device.name,
                        if device.is_default { " (default)" } else { "" }
                    ),
                )
            })
            .collect(),
        Err(error) => vec![("audio.inputs".to_string(), format!("cannot list ({error})"))],
    }
}

/// Which ANGLE actually starts, from the version string of a headless
/// GLES context: ANGLE names itself and its build there (`OpenGL ES 3.0.0
/// (ANGLE 2.1.x git hash: …)`). The DLLs beside the program can match the
/// pin and still not be what loads, if a copy elsewhere on the search path
/// wins, so this is the other half of the `angle` row (D544).
///
/// ANGLE has no headless EGL device on Windows, so the probe is one hidden
/// window with ANGLE alone, as the corpus harness opens one (D195).
fn angle_loaded() -> String {
    let request = Request {
        mode: ContextMode::Window,
        api: Some(Api::Gles30),
        gl: GlChoice::Only(Backend::Angle),
        tiny: false,
        window_size: None,
    };
    match offscreen::run(&request, |_| {}, |gl, _, _| gl.info()) {
        Ok(info) if info.version.contains("ANGLE") => {
            format!("{} on {}", info.version, info.renderer)
        }
        Ok(info) => format!(
            "not ANGLE: the GLES context is {} ({})",
            info.version, info.renderer
        ),
        Err(error) => format!("ANGLE did not start ({error})"),
    }
}

/// The native dependency pin, as the build and the release read it (D536).
const NATIVE_DEPS: &str = include_str!("../../../scripts/native-deps.json");

/// Which ANGLE is in `dir`, judged by its files' SHA-256 against the pin:
/// the pinned version, verified; absent (native GL only); or which file is
/// not the pinned one. A DLL's name says nothing about its version, and a
/// stale or swapped ANGLE is the first thing to rule out when the fallback
/// misbehaves.
pub fn angle_status(dir: &Path) -> String {
    let Ok(manifest) = serde_json::from_str::<serde_json::Value>(NATIVE_DEPS) else {
        return "the built-in pin did not parse".to_string();
    };
    let angle = &manifest["angle"];
    let version = angle["version"].as_str().unwrap_or("?");
    let files: Vec<(&str, &str)> = angle["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|file| Some((file["name"].as_str()?, file["sha256"].as_str()?)))
        .collect();
    let mut missing = Vec::new();
    let mut wrong = Vec::new();
    for (name, pinned) in &files {
        match std::fs::read(dir.join(name)) {
            Ok(bytes) => {
                let digest = sha2::Sha256::digest(&bytes);
                let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
                if hex != *pinned {
                    wrong.push(format!("{name} ({})", hex.get(..12).unwrap_or(&hex)));
                }
            }
            Err(_) => missing.push(*name),
        }
    }
    if missing.len() == files.len() {
        return "not beside the program: native GL only".to_string();
    }
    if missing.is_empty() && wrong.is_empty() {
        return format!(
            "{version} (Electron), all {} files match the pin",
            files.len()
        );
    }
    let mut parts = Vec::new();
    if !wrong.is_empty() {
        parts.push(format!("not the pinned {version}: {}", wrong.join(", ")));
    }
    if !missing.is_empty() {
        parts.push(format!("missing: {}", missing.join(", ")));
    }
    parts.join("; ")
}

/// Whether Spout's library beside the program is the pinned one (D576): the
/// first thing to rule out when Spout output or input says it cannot start.
pub fn spout_status(dir: &Path) -> String {
    let Ok(manifest) = serde_json::from_str::<serde_json::Value>(NATIVE_DEPS) else {
        return "the built-in pin did not parse".to_string();
    };
    let spout = &manifest["spout"];
    let version = spout["version"].as_str().unwrap_or("?");
    let Some((name, pinned)) = spout["files"]
        .as_array()
        .and_then(|files| files.first())
        .and_then(|file| Some((file["name"].as_str()?, file["sha256"].as_str()?)))
    else {
        return "the built-in pin names no Spout library".to_string();
    };
    match std::fs::read(dir.join(name)) {
        Ok(bytes) => {
            let digest = sha2::Sha256::digest(&bytes);
            let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
            if hex == pinned {
                format!("{version}, {name} matches the pin")
            } else {
                format!(
                    "{name} is not the pinned {version} ({})",
                    hex.get(..12).unwrap_or(&hex)
                )
            }
        }
        Err(_) => format!("{name} is not beside the program: Spout cannot start"),
    }
}

/// Prints the report, saves it, and (in a release build, which has no
/// console on Windows) shows where it was saved, in a box that does not
/// hold the process open (D499).
pub fn run() {
    let path = report_path();
    let mut first = true;
    // The file is written before the first probe and after each, so a probe
    // that hangs or crashes leaves a report that says which (R-14).
    let text = report_in_steps(steps(), |text| {
        // A step that cannot be saved is reported once, below, by the final
        // save; the run goes on.
        save_step(&path, text, std::mem::take(&mut first)).ok();
    });
    println!("{text}");
    match save_step(&path, &text, false) {
        Ok(()) => println!(
            "Saved to {} (the run before is {})",
            path.display(),
            previous_path(&path).display()
        ),
        Err(error) => eprintln!("Could not save {}: {error}", path.display()),
    }
    // The box is for a double-clicked run, whose printed report goes
    // nowhere. Piped or redirected, the text is read, and a box would
    // outlive the run holding the reader's pipe (D551).
    if !cfg!(debug_assertions) && !dialog::stdout_is_read() {
        dialog::show_notice(&format!("Diagnostic report saved to\n{}", path.display()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn helper_flags_make_a_helper_role_and_nothing_else_does() -> Result<()> {
        use strobe_diag::Role;
        let helper = |args: &[&str]| role_of(args.iter().copied());
        assert_eq!(helper(&["strobe"]), Role::Show, "a bare launch is the show");
        assert_eq!(
            helper(&["strobe", "--scene", "05", "--fullscreen"]),
            Role::Show,
            "show flags are the show"
        );
        assert_eq!(
            helper(&["strobe", "--screenshot", "out"]),
            Role::Helper("screenshot"),
            "a screenshot run"
        );
        assert_eq!(
            helper(&["strobe", "--screenshot=out", "--scene", "05"]),
            Role::Helper("screenshot"),
            "the = form"
        );
        assert_eq!(
            helper(&["strobe", "--diagnose"]),
            Role::Helper("diagnose"),
            "diagnose"
        );
        assert_eq!(
            helper(&["strobe", "--generate-controls", "a.synScene"]),
            Role::Helper("generate"),
            "a generate worker"
        );
        assert_eq!(
            helper(&["strobe", "--list-ndi"]),
            Role::Helper("list"),
            "a list flag"
        );
        Ok(())
    }

    #[test]
    fn a_probe_that_outlives_its_deadline_becomes_a_timed_out_row() -> Result<()> {
        let rows = within(std::time::Duration::from_millis(50), "slow", || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            vec![("late".to_string(), "never read".to_string())]
        });
        assert_eq!(
            rows,
            vec![("slow".to_string(), "timed out after 0 s".to_string())],
            "the row says so"
        );
        let fast = within(std::time::Duration::from_secs(5), "fast", || {
            vec![("a".to_string(), "b".to_string())]
        });
        assert_eq!(fast.len(), 1, "a quick probe returns its rows");
        Ok(())
    }

    #[test]
    fn a_probe_that_never_returns_leaves_a_row_naming_it_in_the_saved_file() -> Result<()> {
        use std::cell::RefCell;
        let saves: RefCell<Vec<String>> = RefCell::new(Vec::new());
        let seen_during: RefCell<String> = RefCell::new(String::new());
        let steps = vec![
            Step {
                name: "first",
                probe: Box::new(|| vec![("first.row".to_string(), "found".to_string())]),
            },
            Step {
                name: "second",
                probe: Box::new(|| {
                    // The file as it stands while this probe runs.
                    *seen_during.borrow_mut() = saves.borrow().last().cloned().unwrap_or_default();
                    vec![("second.row".to_string(), "found".to_string())]
                }),
            },
        ];
        let text = report_in_steps(steps, |text| saves.borrow_mut().push(text.to_string()));
        let during = seen_during.borrow();
        assert!(
            during.contains("probe.second") && during.contains("did not finish"),
            "the file during the second probe names it:\n{during}"
        );
        assert!(
            during.contains("first.row"),
            "and keeps the first probe's rows:\n{during}"
        );
        assert!(
            saves
                .borrow()
                .first()
                .is_some_and(|first| !first.contains("probe.")),
            "the system section is saved before any probe"
        );
        assert!(
            text.contains("first.row") && text.contains("second.row"),
            "the final report has both:\n{text}"
        );
        assert!(
            !text.contains("did not finish"),
            "and no unfinished row:\n{text}"
        );
        Ok(())
    }

    #[test]
    fn a_folder_without_spouts_library_says_spout_cannot_start() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-spout-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let empty = spout_status(&dir);
        std::fs::write(dir.join("SpoutLibrary.dll"), b"not the pinned build")?;
        let wrong = spout_status(&dir);
        // Scratch space; a leftover is harmless.
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            empty.contains("not beside the program"),
            "a missing library is named: {empty}"
        );
        assert!(
            wrong.contains("not the pinned 2.007.018"),
            "another build is told apart from the shipped one: {wrong}"
        );
        Ok(())
    }

    #[test]
    fn the_probe_always_says_something_about_gl() -> Result<()> {
        let rows = gl_rows();
        assert!(
            rows.iter()
                .any(|(key, _)| key == GL_RENDERER || key == "gl.probe"),
            "either a renderer or the reason there is none: {rows:?}"
        );
        Ok(())
    }

    #[test]
    fn angle_is_judged_by_its_bytes_not_its_name() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-angle-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        assert_eq!(
            angle_status(&dir),
            "not beside the program: native GL only",
            "an empty folder has no ANGLE"
        );
        std::fs::write(dir.join("libGLESv2.dll"), b"not the pinned build")?;
        let stale = angle_status(&dir);
        // Scratch space; a leftover is harmless.
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            stale.contains("not the pinned ")
                && stale.contains(": libGLESv2.dll")
                && stale.contains("missing: "),
            "a file with the right name and the wrong bytes is named: {stale}"
        );
        Ok(())
    }

    #[test]
    fn the_report_is_saved_beside_the_logs() -> Result<()> {
        assert_eq!(
            report_path().parent(),
            Some(paths::base_dir().as_path()),
            "diagnose.txt lives in the base directory"
        );
        Ok(())
    }

    #[test]
    fn a_second_report_keeps_the_first_as_the_previous_one() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-diagnose-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("diagnose.txt");
        save(&path, "first")?;
        let first_alone = !previous_path(&path).exists();
        save(&path, "second")?;
        save(&path, "third")?;
        let current = std::fs::read_to_string(&path)?;
        let previous = std::fs::read_to_string(previous_path(&path))?;
        let files = std::fs::read_dir(&dir)?.count();
        // Scratch space; a leftover is harmless.
        let _ = std::fs::remove_dir_all(&dir);
        assert!(first_alone, "the first report has no previous one");
        assert_eq!(current, "third", "diagnose.txt is the newest report");
        assert_eq!(previous, "second", "the previous file is the run before");
        assert_eq!(files, 2, "only one older report is kept");
        Ok(())
    }
}

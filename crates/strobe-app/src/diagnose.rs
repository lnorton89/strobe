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
//! WGL-only driver on Windows (the native window probe is R-14's T480 part).
//!
//! The probes that can hang in a driver or a service run **in a child
//! process with a deadline** (D955): the GL context, the ANGLE window, the
//! MIDI ports and the display list. winit makes one event loop per process,
//! so the child is also what lets the display list and the ANGLE window each
//! have one. `strobe --diagnose-probe <name>` prints `key=value` rows and
//! exits; a child still running at its deadline is killed and leaves a
//! `timed out` row. The audio inputs stay on a thread under a deadline.
//!
//! The report is built **one probe at a time** and the file is written
//! before the first probe and after each ([`report_in_steps`]): a driver
//! call that hangs or kills the process leaves a file whose last row names
//! the probe that did not finish.
//!
//! The release build has no console of its own on Windows. Started from a
//! shell it prints on that shell's console (D1055); double-clicked, the report
//! is shown only through `diagnose.txt` beside the logs, whose location is
//! shown in a dialog.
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
const HELPER_FLAGS: [(&str, &str); 11] = [
    ("--link-helper", "link-helper"),
    ("--screenshot", "screenshot"),
    ("--diagnose", "diagnose"),
    ("--diagnose-probe", "diagnose"),
    ("--watch-perf", "watch-perf"),
    ("--list-cameras", "list"),
    ("--list-spout", "list"),
    ("--list-ndi", "list"),
    ("--generate-controls", "generate"),
    ("--make-remote-trust", "trust"),
    ("--check-for-updates", "update"),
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

/// The report's probes: GL (headless), the displays, MIDI and the audio
/// inputs, each under a deadline, and on Windows the ANGLE and Spout DLLs
/// beside the program and the ANGLE that actually loads.
pub fn steps() -> Vec<Step<'static>> {
    let mut steps = vec![
        Step {
            name: "gl-headless",
            probe: Box::new(|| child_probe("gl-headless", CHILD_DEADLINE)),
        },
        Step {
            name: "gl-native",
            probe: Box::new(|| child_probe("gl-native", CHILD_DEADLINE)),
        },
        Step {
            name: "displays",
            probe: Box::new(|| child_probe("displays", CHILD_DEADLINE)),
        },
        Step {
            name: "midi",
            probe: Box::new(|| child_probe("midi", CHILD_DEADLINE)),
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
            probe: Box::new(|| child_probe("angle-loaded", CHILD_DEADLINE)),
        });
    }
    steps
}

/// How long a probe child may run. Five of them can hang in a row and the
/// package lane gives the whole `--diagnose` sixty seconds, so each gets a
/// short one: a healthy probe takes well under a second.
const CHILD_DEADLINE: std::time::Duration = std::time::Duration::from_secs(6);

/// What a probe child prints for `name`: `key=value` rows, one per line.
/// `strobe --diagnose-probe <name>` runs this and exits.
pub fn probe_rows(name: &str) -> Option<Rows> {
    Some(match name {
        "gl-headless" => gl_rows(),
        "gl-native" => gl_native_rows(),
        "displays" => display_rows(),
        "midi" => midi_rows(),
        "angle-loaded" => vec![("angle.loaded".to_string(), angle_loaded())],
        _ => return None,
    })
}

/// Runs a probe child (`--diagnose-probe`) and prints its rows in the form
/// [`parse_rows`] reads. The exit code says whether the name was known.
pub fn run_probe(name: &str) -> std::process::ExitCode {
    // A crash in a driver ends this process quietly; a report window would
    // wait for a click nobody makes, with the parent waiting for it.
    strobe_diag::process::quiet_faults();
    misbehave_if_asked(name);
    let Some(rows) = probe_rows(name) else {
        eprintln!("unknown probe `{name}`");
        return std::process::ExitCode::FAILURE;
    };
    println!("{}", format_rows(&rows));
    std::process::ExitCode::SUCCESS
}

/// Hangs, crashes or leaves a process behind when [`FAULT_ENV`] asks, so the
/// parent's handling of a bad probe can be tested for real.
fn misbehave_if_asked(name: &str) {
    let Ok(fault) = std::env::var(FAULT_ENV) else {
        return;
    };
    std::fs::write(
        paths::base_dir().join(format!("probe-{name}.pid")),
        std::process::id().to_string(),
    )
    .ok();
    match fault.as_str() {
        "hang" => loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
        },
        "crash" => crate::fault::crash(),
        "orphan" => {
            // Inherits this process's output and outlives it.
            let mut holder = if cfg!(windows) {
                let mut command = std::process::Command::new("ping");
                command.args(["-n", "8", "127.0.0.1"]);
                command
            } else {
                let mut command = std::process::Command::new("sleep");
                command.arg("8");
                command
            };
            holder
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            holder.spawn().ok();
            println!("probe.fault=orphan");
            std::process::exit(0);
        }
        _ => {}
    }
}

/// Rows as `key=value` lines; a newline in a value would split its row, so
/// it becomes a space.
fn format_rows(rows: &[(String, String)]) -> String {
    rows.iter()
        .map(|(key, value)| format!("{key}={}", value.replace(['\r', '\n'], " ")))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The rows in a probe child's output: every line with an `=` in it. Any
/// other line (a driver's chatter on stdout) is ignored.
fn parse_rows(output: &str) -> Rows {
    output
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(key, _)| !key.is_empty() && !key.contains(char::is_whitespace))
        .map(|(key, value)| (key.to_string(), value.trim().to_string()))
        .collect()
}

/// How much of the run the probe children may use between them. Each has its
/// own deadline, but six hangs in a row must still leave the package lane's
/// sixty seconds (D955): once this is spent the rest are skipped, with a row.
const CHILDREN_BUDGET: std::time::Duration = std::time::Duration::from_secs(36);

/// When the first probe child started, for [`CHILDREN_BUDGET`].
static CHILDREN_STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// The variable that moves the child deadline, in milliseconds. For the
/// tests, which hang a probe on purpose and cannot wait six seconds.
const DEADLINE_ENV: &str = "STROBE_DIAGNOSE_PROBE_DEADLINE_MS";

/// The variable that makes a probe child misbehave, for the tests only:
/// `hang`, `crash` or `orphan` (it starts a process that outlives it and
/// holds its output open, as a crash reporter would). Every probe obeys it,
/// and writes its process id to `probe-<name>.pid` in `STROBE_DIAG_DIR`.
const FAULT_ENV: &str = "STROBE_DIAGNOSE_PROBE_FAULT";

/// Runs this program as `--diagnose-probe <name>` under `deadline`, or as
/// much of it as the children's budget has left.
fn child_probe(name: &str, deadline: std::time::Duration) -> Rows {
    let deadline = std::env::var(DEADLINE_ENV)
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .map_or(deadline, std::time::Duration::from_millis);
    let spent = CHILDREN_STARTED
        .get_or_init(std::time::Instant::now)
        .elapsed();
    let Some(left) = CHILDREN_BUDGET
        .checked_sub(spent)
        .filter(|left| *left >= std::time::Duration::from_secs(1))
    else {
        return vec![(
            format!("probe.{name}"),
            "skipped: the earlier probes used up the time".to_string(),
        )];
    };
    let Ok(exe) = std::env::current_exe() else {
        return vec![(
            format!("probe.{name}"),
            "cannot find the program to run the probe".to_string(),
        )];
    };
    let mut command = std::process::Command::new(exe);
    command.arg("--diagnose-probe").arg(name);
    run_child(command, name, deadline.min(left))
}

/// How long, once the probe has ended, its output is still waited for: a
/// process it started can hold the pipe open (a crash reporter does), and
/// the report must not wait for that.
const OUTPUT_GRACE: std::time::Duration = std::time::Duration::from_secs(1);

/// Ends `child` and the processes it started, and waits for it a little. On
/// Windows `taskkill /T` takes the tree; a driver-stuck process can be slow
/// to die, so the wait is bounded and the report goes on without it.
fn end_tree(child: &mut std::process::Child) {
    if cfg!(windows) {
        strobe_diag::process::no_console(&mut std::process::Command::new("taskkill"))
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .ok();
    }
    child.kill().ok();
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(2) {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Runs `command`, waits up to `deadline` and returns the rows it printed.
/// A child still running then is ended with its tree, and the answer is one
/// `probe.<name>: timed out` row; a child that fails to start, or exits
/// without a row, says so in a row too. The report is never left without a
/// line for the probe, and nothing here waits without a bound.
fn run_child(
    mut command: std::process::Command,
    name: &str,
    deadline: std::time::Duration,
) -> Rows {
    use std::io::Read as _;
    use std::process::Stdio;
    use std::sync::{Arc, Mutex, PoisonError};
    let row = |text: String| vec![(format!("probe.{name}"), text)];
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return row(format!("could not start the probe ({error})")),
    };
    let Some(mut stdout) = child.stdout.take() else {
        end_tree(&mut child);
        return row("the probe had no output pipe".to_string());
    };
    // Read on a thread that is never joined: it ends when every holder of
    // the pipe has closed it, which a process the probe started may delay
    // for ever. What it has read is shared as it comes.
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let (ended, ended_at) = std::sync::mpsc::channel::<()>();
    let shared = Arc::clone(&bytes);
    std::thread::spawn(move || {
        let mut chunk = [0_u8; 4096];
        while let Ok(read) = stdout.read(&mut chunk) {
            if read == 0 {
                break;
            }
            shared
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(chunk.get(..read).unwrap_or_default());
        }
        // The receiver is gone when the grace ran out; nobody waits.
        ended.send(()).ok();
    });
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() >= deadline => break None,
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
            Err(error) => {
                end_tree(&mut child);
                return row(format!("could not wait for the probe ({error})"));
            }
        }
    };
    let Some(status) = status else {
        end_tree(&mut child);
        return row(format!(
            "timed out after {} s (the probe was ended)",
            deadline.as_secs().max(1)
        ));
    };
    ended_at.recv_timeout(OUTPUT_GRACE).ok();
    let text =
        String::from_utf8_lossy(&bytes.lock().unwrap_or_else(PoisonError::into_inner)).into_owned();
    let rows = parse_rows(&text);
    if rows.is_empty() {
        return row(format!("the probe ended ({status}) without a row"));
    }
    rows
}

/// The native window GL facts: a hidden window with the platform's own
/// driver (WGL on Windows, GLX or EGL elsewhere), desktop 3.3 core, the
/// context the show uses by default. The headless probe cannot see a
/// WGL-only driver; this is the row that can (R-14). A hang is the
/// parent's deadline's problem, which is why it runs in a child.
fn gl_native_rows() -> Rows {
    let request = Request {
        mode: ContextMode::Window,
        api: Some(Api::DesktopCore33),
        gl: GlChoice::Only(Backend::Native),
        tiny: false,
        window_size: None,
    };
    match offscreen::run(&request, |_| {}, |gl, _, _| gl.info()) {
        Ok(info) => native_rows(Ok(&info.vendor), &info.renderer, &info.version),
        Err(error) => native_rows(Err(&error.to_string()), "", ""),
    }
}

/// The rows for a native probe's outcome: the three GL strings, or why no
/// 3.3 core context could be made.
fn native_rows(outcome: Result<&str, &str>, renderer: &str, version: &str) -> Rows {
    match outcome {
        Ok(vendor) => vec![
            (
                "gl.native".to_string(),
                "context made (desktop 3.3 core)".to_string(),
            ),
            ("gl.native.vendor".to_string(), vendor.to_string()),
            ("gl.native.renderer".to_string(), renderer.to_string()),
            ("gl.native.version".to_string(), version.to_string()),
        ],
        Err(error) => vec![(
            "gl.native".to_string(),
            format!("no desktop 3.3 core context ({error})"),
        )],
    }
}

/// The display list, one row per display, from a winit event loop of its
/// own (this runs in a probe child, where the loop is free to make).
fn display_rows() -> Rows {
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, EventLoop};
    use winit::window::WindowId;

    struct Lister(Option<Vec<strobe_diag::displays::Display>>);
    impl ApplicationHandler for Lister {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            self.0 = Some(
                event_loop
                    .available_monitors()
                    .map(|monitor| strobe_diag::displays::Display {
                        name: monitor.name(),
                        size: [monitor.size().width, monitor.size().height],
                        position: [monitor.position().x, monitor.position().y],
                        refresh_millihertz: monitor.refresh_rate_millihertz(),
                        scale: monitor.scale_factor(),
                    })
                    .collect(),
            );
            event_loop.exit();
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
    }
    let mut lister = Lister(None);
    let ran = EventLoop::new()
        .map_err(|error| error.to_string())
        .and_then(|event_loop| {
            event_loop
                .run_app(&mut lister)
                .map_err(|error| error.to_string())
        });
    match (ran, lister.0) {
        (Ok(()), Some(displays)) if displays.is_empty() => {
            vec![("displays".to_string(), "none reported".to_string())]
        }
        (Ok(()), Some(displays)) => displays
            .iter()
            .map(|display| ("display".to_string(), display.describe()))
            .collect(),
        (Err(error), _) => vec![("displays".to_string(), format!("cannot list ({error})"))],
        (Ok(()), None) => vec![("displays".to_string(), "the loop never started".to_string())],
    }
}

/// The MIDI ports the system lists, inputs then outputs.
fn midi_rows() -> Rows {
    match strobe_io::list_midi_ports() {
        Ok((inputs, outputs)) => midi_port_rows(&inputs, &outputs),
        Err(error) => vec![("midi.ports".to_string(), format!("cannot list ({error})"))],
    }
}

/// The report rows for MIDI port names: one per port, or a row saying none.
fn midi_port_rows(inputs: &[String], outputs: &[String]) -> Rows {
    let mut rows = Rows::new();
    for (key, none, names) in [
        ("midi.input", "midi.inputs", inputs),
        ("midi.output", "midi.outputs", outputs),
    ] {
        if names.is_empty() {
            rows.push((none.to_string(), "none found".to_string()));
        }
        rows.extend(names.iter().map(|name| (key.to_string(), name.clone())));
    }
    rows
}

/// The log line for the capture devices the system lists: how many, and the
/// defaults by name (R-16). The device list is what the Settings pane shows,
/// so a session log can say which input the show would have used.
pub fn audio_devices_line(devices: &[strobe_audio::capture::DeviceInfo]) -> String {
    use strobe_audio::capture::DeviceKind;
    let default_of = |kind: DeviceKind| {
        devices
            .iter()
            .find(|device| device.kind == kind && device.is_default)
            .map_or("none".to_string(), |device| device.name.clone())
    };
    format!(
        "{} capturable device(s); default input: {}; default output (loopback): {}",
        devices.len(),
        default_of(DeviceKind::Input),
        default_of(DeviceKind::Loopback)
    )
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
            "{version} (built from source), all {} files match the pin",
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
            helper(&["strobe", "--check-for-updates"]),
            Role::Helper("update"),
            "an update check is a helper run and rotates no show log"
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

    /// A command that prints `text` and exits, on any host.
    fn echoing(text: &str) -> std::process::Command {
        let mut command = if cfg!(windows) {
            let mut command = std::process::Command::new("cmd");
            command.args(["/C", "echo", text]);
            command
        } else {
            let mut command = std::process::Command::new("echo");
            command.arg(text);
            command
        };
        command.env("STROBE_TEST", "1");
        command
    }

    /// A command that does nothing for thirty seconds, on any host.
    fn hanging() -> std::process::Command {
        if cfg!(windows) {
            let mut command = std::process::Command::new("ping");
            command.args(["-n", "30", "127.0.0.1"]);
            command
        } else {
            let mut command = std::process::Command::new("sleep");
            command.arg("30");
            command
        }
    }

    #[test]
    fn a_child_probe_that_hangs_is_ended_at_its_deadline_and_the_file_is_still_written()
    -> Result<()> {
        use std::cell::RefCell;
        let started = std::time::Instant::now();
        let saves: RefCell<Vec<String>> = RefCell::new(Vec::new());
        let steps = vec![
            Step {
                name: "stuck",
                probe: Box::new(|| {
                    run_child(hanging(), "stuck", std::time::Duration::from_secs(1))
                }),
            },
            Step {
                name: "after",
                probe: Box::new(|| vec![("after.ran".to_string(), "yes".to_string())]),
            },
        ];
        let text = report_in_steps(steps, |text| saves.borrow_mut().push(text.to_string()));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "the hang was waited out instead of ended: {:?}",
            started.elapsed()
        );
        assert!(
            text.contains("probe.stuck") && text.contains("timed out after 1 s"),
            "a timed out row names the probe: {text}"
        );
        assert!(
            text.contains("after.ran"),
            "the next probe still ran: {text}"
        );
        let last = saves.borrow().last().cloned().unwrap_or_default();
        assert_eq!(last, text, "the file written last is the whole report");
        Ok(())
    }

    #[test]
    fn a_child_probe_that_answers_gives_its_rows() -> Result<()> {
        let rows = run_child(
            echoing("midi.input=LaunchpadMini"),
            "midi",
            std::time::Duration::from_secs(20),
        );
        assert_eq!(
            rows,
            vec![("midi.input".to_string(), "LaunchpadMini".to_string())],
            "the row came through the pipe"
        );
        let silent = run_child(
            echoing("nothing"),
            "midi",
            std::time::Duration::from_secs(20),
        );
        assert_eq!(silent.len(), 1, "one row says so: {silent:?}");
        assert!(
            silent.iter().any(|(key, _)| key == "probe.midi"),
            "named for the probe: {silent:?}"
        );
        let missing = run_child(
            std::process::Command::new("strobe-no-such-program"),
            "midi",
            std::time::Duration::from_secs(1),
        );
        assert!(
            missing
                .iter()
                .any(|(_, value)| value.contains("could not start")),
            "a child that cannot start is a row, not a failure: {missing:?}"
        );
        Ok(())
    }

    #[test]
    fn probe_rows_survive_the_pipe_and_ignore_chatter() -> Result<()> {
        let rows = vec![
            ("gl.vendor".to_string(), "Intel".to_string()),
            (
                "gl.version".to_string(),
                "3.3 = core\nsecond line".to_string(),
            ),
        ];
        let back = parse_rows(&format!("driver says hello\n{}\n", format_rows(&rows)));
        assert_eq!(back.len(), 2, "chatter dropped, rows kept: {back:?}");
        assert_eq!(
            back.get(1).map(|(_, value)| value.as_str()),
            Some("3.3 = core second line"),
            "an = in a value stays and a newline becomes a space"
        );
        assert!(
            probe_rows("no-such-probe").is_none(),
            "unknown names refused"
        );
        Ok(())
    }

    #[test]
    fn the_native_probe_says_context_made_or_why_not() -> Result<()> {
        let made = native_rows(Ok("AMD"), "Radeon RX 580", "3.3.0");
        assert_eq!(made.len(), 4, "state and three strings: {made:?}");
        assert!(
            made.iter()
                .any(|(k, v)| k == "gl.native.renderer" && v == "Radeon RX 580"),
            "the renderer: {made:?}"
        );
        let failed = native_rows(Err("no pixel format"), "", "");
        assert!(
            failed
                .iter()
                .any(|(k, v)| k == "gl.native" && v.contains("no pixel format")),
            "the reason: {failed:?}"
        );
        Ok(())
    }

    #[test]
    fn midi_ports_become_rows_and_an_empty_side_says_none() -> Result<()> {
        let rows = midi_port_rows(&["Launchpad".to_string()], &[]);
        assert_eq!(
            rows,
            vec![
                ("midi.input".to_string(), "Launchpad".to_string()),
                ("midi.outputs".to_string(), "none found".to_string()),
            ],
            "one input, no outputs"
        );
        Ok(())
    }

    #[test]
    fn the_audio_line_names_both_defaults() -> Result<()> {
        use strobe_audio::capture::{DeviceInfo, DeviceKind};
        let device = |name: &str, kind, is_default| DeviceInfo {
            id: name.to_string(),
            name: name.to_string(),
            kind,
            is_default,
        };
        let line = audio_devices_line(&[
            device("Mic", DeviceKind::Input, true),
            device("Line", DeviceKind::Input, false),
            device("Speakers", DeviceKind::Loopback, true),
        ]);
        assert_eq!(
            line, "3 capturable device(s); default input: Mic; default output (loopback): Speakers",
            "the line"
        );
        assert!(
            audio_devices_line(&[]).contains("default input: none"),
            "no devices"
        );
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

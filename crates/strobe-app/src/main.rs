// ============================================================================
// Module:       strobe_app (binary crate root)
// Description:  The `strobe` desktop app: a control window with a scene
//               browser and controls, and an output window for the show.
//
// Dependencies: winit (event loop), egui (control UI), clap (command line);
//               strobe-gfx (GL), strobe-scene (scenes and controls),
//               strobe-diag (logging, crash capture)
// ============================================================================

//! `strobe`: the desktop app.
//!
//! ```text
//! cargo run --release -p strobe-app -- --scene 05-domain-warp
//! cargo run --release -p strobe-app -- --gl angle --render-scale 0.5
//! cargo run --release -p strobe-app -- --scene 05 --screenshot target/shot --frames 60
//! cargo run --release -p strobe-app -- --diagnose
//! ```
//!
//! Two windows share one GL context. The *output* window shows the scene
//! letterboxed and waits for vertical blank; the *control* window runs
//! egui at a lower rate and shows a live preview next to the controls.
//! See [`strobe_app::app`] for the frame loop.
//!
//! ## Start-up order
//!
//! This is the order `strobe_diag`'s crate docs prescribe, and it matters:
//!
//! 1. register the notifier (how a person is told about a crash);
//! 2. if this process is the crash *monitor* (the same executable, started
//!    with a hidden argument), run that and exit;
//! 3. `strobe_diag::init_as(role)`: logger, panic hook and, for the show
//!    only, the background system probe and the crash-file prune (R-15);
//! 4. `--diagnose` prints the report and exits;
//! 5. arm native crash capture and hold the handle for the whole run;
//! 6. open the windows (the GL context's facts go into the session
//!    context), then the event loop.
//!
//! ## Startup failures
//!
//! The release build is a Windows GUI application with no console, so a
//! failure to start (no usable OpenGL, no display) is reported as a
//! structured failure in the session log *and* shown in a dialog, the same
//! dialog the crash notifier uses.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{Context as _, Result};
use clap::Parser as _;
use std::process::ExitCode;
use std::time::Duration;
use strobe_app::{app, cli, diagnose, dialog, generate, library};
use strobe_diag::failure::{self, Failure, Subsystem};
use winit::event_loop::EventLoop;

/// How long to wait for the log writer at exit.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(2);

fn main() -> ExitCode {
    // 0: `--gl angle-*` sets ANGLE's backend through the environment, which
    // is only sound before any thread exists (D485).
    let _ = strobe_gfx::gl::angle::choose_from_args(std::env::args_os());
    // 1 and 2: before anything that can fail, because the monitor process
    // reports native crashes with the notifier.
    strobe_diag::notify::set_notifier(|notice| dialog::show_error(&dialog::crash_text(notice)));
    if strobe_diag::crash::run_monitor_if_requested(std::env::args_os()) {
        return ExitCode::SUCCESS;
    }
    // 3. A helper run (screenshot, diagnose, a list flag, a generate
    // worker) logs on its own and leaves the show's logs and crash reports
    // alone (R-15).
    let session = strobe_diag::init_as(diagnose::role_of(std::env::args_os()));
    if std::env::var_os("STROBE_NEW_SHADERS").is_some_and(|value| value == "1") {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |now| now.as_millis() as u32);
        strobe_scene::assemble::make_new_to_the_driver(seed);
        log::warn!(
            "STROBE_NEW_SHADERS: every scene's programs are new to the graphics driver in this run (a measurement, D1178)"
        );
    }
    // A replacement for a Strobe that a driver reset froze (R-07, D983) waits
    // for it to end before it opens a window or a port.
    strobe_diag::restart::wait_for_predecessor();

    let cli = match cli::Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if error.use_stderr() => {
            // On a terminal, clap's own message with the usage line; then
            // the log and the dialog, as for any other startup failure. The
            // log is flushed here because this path returns before `run`'s.
            // The release build has no console of its own: join the shell's
            // so the message shows there (D1055). The dialog is raised as
            // well, unless a program reads the message from a file or a pipe
            // (D1216).
            strobe_diag::console::attach_for_output();
            // Nothing to do if it cannot be printed: the log and the dialog follow.
            let _ = error.print();
            report_failure(
                Subsystem::Arguments,
                &error.to_string(),
                false,
                session.log_file.as_deref(),
                dialog::start_failure_is_only_printed(),
            );
            strobe_diag::logger::flush(FLUSH_TIMEOUT);
            // Not 1: the same command will be refused again (D454).
            return ExitCode::from(cli::REFUSED_EXIT);
        }
        // --help and --version: print and stop, on the shell's console.
        Err(error) => {
            strobe_diag::console::attach_for_output();
            error.exit()
        }
    };
    // Nobody watches a screenshot run or a generate worker: a failure must
    // be logged and end the process, not wait on a box.
    if cli.screenshot.is_some() || cli.generate_controls.is_some() || cli.link_helper.is_some() {
        dialog::set_unattended();
    }
    // A screenshot is a pure function of time, a script's own randomness
    // included (D912).
    if cli.screenshot.is_some() {
        strobe_app::script::set_deterministic();
    }
    // A venue autostart (D450): a crash notice is logged and written, never
    // put in a box over the show, here or in the crash monitor (which learns
    // it when it is started, below). A stop after the windows opened is
    // likewise only logged, so the process exits and the launcher restarts
    // it. A failure to start still gets its box: there is no show to cover.
    let quiet_stop = cli.no_boxes_over_the_show();
    if quiet_stop {
        strobe_diag::notify::set_unattended();
    }
    // 4.
    if let Some(name) = &cli.diagnose_probe {
        return diagnose::run_probe(name);
    }
    // The modes below print text and exit: print on the console the shell
    // has, if any (D1055). Not the probes above, whose output a parent reads
    // through a pipe, and not the app itself.
    if cli.diagnose || cli.check_for_updates || cli.list_live().is_some() {
        strobe_diag::console::attach_for_output();
    }
    if cli.diagnose {
        diagnose::run();
        return ExitCode::SUCCESS;
    }
    if cli.check_for_updates {
        strobe_app::update::run();
        return ExitCode::SUCCESS;
    }
    if let Some(kind) = cli.list_live() {
        return list_live(kind);
    }
    // Media choices of `camera:<name>`, `spout:<name>` and `ndi:<name>` open
    // through this (D528, D575).
    strobe_app::live::install();
    // Venue mode (D288): make a trust file and exit. No windows, no log
    // session beyond the one already open.
    if let Some(path) = &cli.make_remote_trust {
        strobe_diag::console::attach_for_output();
        let made = strobe_app::venue::make(path);
        let (Ok(text) | Err(text)) = &made;
        if made.is_ok() {
            println!("{text}");
        } else {
            eprintln!("{text}");
        }
        // The release build has no console of its own on Windows: the box is
        // for a run whose text nobody can read (D1055).
        let read = if made.is_ok() {
            dialog::stdout_is_read()
        } else {
            dialog::stderr_is_read()
        };
        if !cfg!(debug_assertions) && !read {
            dialog::show_error(text);
        }
        strobe_diag::logger::flush(FLUSH_TIMEOUT);
        return if made.is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    // The live performance feed (D567): watch another Strobe, no windows.
    if let Some(host) = cli.watch_perf {
        return watch_perf(&cli, host);
    }
    // The link helper (G-15, D996): no windows of its own beyond one hidden
    // one, no show; it ends when the app's end of its pipe closes.
    if let Some(backend) = cli.link_helper.as_deref() {
        let dir = cli
            .link_helper_dir
            .clone()
            .unwrap_or_else(|| strobe_diag::paths::base_dir().join("shader-cache"));
        let served = strobe_app::link_helper::run(backend, &dir);
        strobe_diag::logger::flush(FLUSH_TIMEOUT);
        return if served {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if let Some(args) = generate_worker(&cli) {
        let wrote = generate::worker(&args);
        strobe_diag::logger::flush(FLUSH_TIMEOUT);
        return if wrote {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    // 5. Held until `main` returns; dropping it detaches the handler.
    let _crash_capture = strobe_diag::crash::start_monitor();
    // A scene's pictures are decoded on a thread of their own: below normal
    // priority, so on an old laptop the decode yields to the frame loop and
    // the driver's worker threads (G-10).
    strobe_gfx::set_picture_decode_hook(|| {
        // Nothing to do if Windows refuses: the decoder just runs at normal priority.
        let _ = strobe_diag::threads::lower_current_priority();
    });
    // The renderer says which pass it is drawing, so a crash report has a
    // `pass` line (D811). One relaxed store per pass, nothing allocated.
    strobe_gfx::player::observe_passes(|pass| match pass {
        Some(index) => strobe_diag::context::note_pass(index),
        None => strobe_diag::context::clear_pass(),
    });

    // A frozen frame loop is logged and dumped (R-13); the loop's first beat
    // arms it, and a shutdown disarms it, since closing can be slow.
    strobe_diag::stall::start();
    let screenshot = cli.screenshot.is_some();
    let outcome = run(cli);
    strobe_diag::stall::disarm();
    strobe_diag::logger::flush(FLUSH_TIMEOUT);
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(Stopped {
            error,
            after_start,
            beyond_recovery,
        }) => {
            let mut message = format!("{error:#}");
            // A context this process could not bring back: another process may
            // (D1170). Not for a screenshot, whose caller waits for this one.
            if beyond_recovery && !screenshot {
                use strobe_diag::restart::{Outcome, System, after_failed_recovery};
                match after_failed_recovery(&System) {
                    Outcome::Relaunched => {
                        strobe_diag::logger::flush(FLUSH_TIMEOUT);
                        return ExitCode::FAILURE;
                    }
                    Outcome::ExitedForLauncher => {}
                    Outcome::Stayed(why) | Outcome::ReplacementFailed(why) => {
                        message.push_str(&format!("\n\n{why}."));
                    }
                }
            }
            report_failure(
                Subsystem::Context,
                &message,
                after_start,
                session.log_file.as_deref(),
                (after_start && quiet_stop)
                    .then_some("a fullscreen launch, so the launcher can restart it, D450"),
            );
            ExitCode::FAILURE
        }
    }
}

/// `--watch-perf HOST:PORT --remote-trust FILE`: print the host's samples
/// until `--perf-seconds`, Ctrl+C or a refusal (D567).
fn watch_perf(cli: &cli::Cli, host: std::net::SocketAddr) -> ExitCode {
    use strobe_app::perf_watch::{self, Ended, Watch};
    // The release build has no console, so Windows would send it no Ctrl+C
    // and show none of what it prints. Join the console it was started
    // from, if any, and stop on Ctrl+C or Ctrl+Break (D1055).
    let console = strobe_diag::console::prepare_for_interrupt();
    if !console.console {
        log::info!(
            "watch-perf: no console to type Ctrl+C in; use --perf-seconds or end the process"
        );
    }
    let path = cli
        .remote_trust
        .as_ref()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    let plan = strobe_app::trusted::load_plan(&path, &strobe_app::trusted::new_controller_id());
    let ended = match plan {
        Ok(plan) => {
            let watch = Watch {
                host,
                plan,
                csv: cli.perf_csv.clone(),
                limit: cli.perf_seconds.map(Duration::from_secs),
            };
            log::info!("watch-perf: watching {host}");
            perf_watch::run(
                &watch,
                &mut std::io::stdout(),
                strobe_diag::console::stop_flag(),
            )
        }
        Err(why) => Ended::Refused(why),
    };
    let code = match &ended {
        // A watch that heard nothing is not a soak that passed: a script
        // must see it fail.
        Ended::Done { samples: 0 } => {
            let why = format!("No performance samples arrived from {host}.");
            log::warn!("watch-perf: {why}");
            eprintln!("{why}");
            ExitCode::FAILURE
        }
        Ended::Done { samples } => {
            log::info!("watch-perf: done after {samples} samples");
            ExitCode::SUCCESS
        }
        Ended::Refused(why) => {
            eprintln!("{why}");
            // Double-clicked, the text goes nowhere (D551).
            if !cfg!(debug_assertions) && !dialog::stdout_is_read() {
                dialog::show_error(why);
            }
            ExitCode::from(cli::REFUSED_EXIT)
        }
    };
    strobe_diag::logger::flush(FLUSH_TIMEOUT);
    code
}

/// `--list-cameras`, `--list-spout`, `--list-ndi`: the sources of `kind`,
/// one per line as the media path that shows each, on stdout and in the log.
fn list_live(kind: strobe_scene::live::Kind) -> ExitCode {
    let started = std::time::Instant::now();
    let listed = strobe_app::live::list(kind);
    let took = started.elapsed().as_secs_f64() * 1000.0;
    let noun = kind.noun();
    let code = match listed {
        Ok(names) if names.is_empty() => {
            println!("No {noun}s ({took:.1} ms).");
            log::info!("{noun}: none listed in {took:.1} ms");
            ExitCode::SUCCESS
        }
        Ok(names) => {
            log::info!("{noun}: {} listed in {took:.1} ms", names.len());
            for name in &names {
                println!("{}{name}", kind.prefix());
                log::info!("{noun}: {name}");
            }
            ExitCode::SUCCESS
        }
        Err(problem) => {
            eprintln!("Listing {noun}s failed: {problem}");
            log::error!("{noun}: listing failed: {problem}");
            ExitCode::FAILURE
        }
    };
    strobe_diag::logger::flush(FLUSH_TIMEOUT);
    code
}

/// Why a run ended in failure, and whether the windows had opened by then.
/// The worker's arguments, when this process is a generate-controls worker
/// (D202).
fn generate_worker(cli: &cli::Cli) -> Option<generate::WorkerArgs> {
    let scene = cli.generate_controls.clone()?;
    let library = cli
        .generate_library
        .clone()
        .or_else(|| scene.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let report = cli
        .generate_report
        .clone()
        .unwrap_or_else(|| scene.with_extension("generate.json"));
    Some(generate::WorkerArgs {
        scene,
        library,
        report,
        merge: cli.generate_merge,
    })
}

struct Stopped {
    error: anyhow::Error,
    after_start: bool,
    /// The graphics context was lost and could not be rebuilt.
    beyond_recovery: bool,
}

fn run(cli: cli::Cli) -> Result<(), Stopped> {
    let before_start = |error: anyhow::Error| Stopped {
        error,
        after_start: false,
        beyond_recovery: false,
    };
    let library_dir = library::resolve(&cli.library);
    let (library, scan_error) = match library::Library::scan(&library_dir) {
        Ok(library) => (library, None),
        Err(error) => (
            library::Library {
                dir: library_dir.clone(),
                folders: Vec::new(),
                entries: Vec::new(),
            },
            Some(error),
        ),
    };
    // A shutdown or a log-off saves and closes like any exit (D1291).
    strobe_diag::session_end::watch();
    let event_loop = EventLoop::<strobe_app::ui::UserEvent>::with_user_event()
        .build()
        .context("could not start the window system")
        .map_err(before_start)?;
    let mut app = app::App::new(cli, library, scan_error, event_loop.create_proxy());
    let looped = event_loop
        .run_app(&mut app)
        .context("the event loop failed");
    let after_start = app.started();
    looped.map_err(|error| Stopped {
        error,
        after_start,
        beyond_recovery: false,
    })?;
    match app.failure() {
        Some(message) => Err(Stopped {
            error: anyhow::anyhow!("{message}"),
            after_start,
            beyond_recovery: app.beyond_recovery(),
        }),
        None => Ok(()),
    }
}

/// Records a failure and shows it where the person will see it. A failure
/// after the windows opened (a context that could not be recovered, say)
/// is the app stopping, not a failed start, and the record says which.
/// With `unboxed` it is only recorded, and the log says that reason: a venue
/// launch's stop (D450), or a failed start whose message a program reads
/// (D1216).
fn report_failure(
    subsystem: Subsystem,
    message: &str,
    after_start: bool,
    log_file: Option<&std::path::Path>,
    unboxed: Option<&str>,
) {
    let (phase, action) = if after_start {
        ("run", "Strobe stopped")
    } else {
        ("startup", "Strobe did not start")
    };
    failure::report(
        Failure::new(subsystem, phase)
            .message(message)
            .action(action),
    );
    if let Some(why) = unboxed {
        log::error!("{action} (no box: {why})");
        return;
    }
    let mut text = message.to_string();
    if let Some(path) = log_file {
        text.push_str(&format!("\n\nLog: {}", path.display()));
    }
    dialog::show_error(&text);
}

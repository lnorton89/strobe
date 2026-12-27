// ============================================================================
// Module:       xtask::ci
// Description:  `cargo xtask ci`: the checks .github/workflows/ci.yml runs, as
//               named lanes with the host policy in Rust, a strict mode for CI
//               and a doctor that lists what this machine can run.
//
// Dependencies: clap, anyhow, std::process; crate::changelog, crate::brand,
//               crate::credits and crate::decisions (the in-process
//               generated-file checks), crate::package (the package lane),
//               crate::process (stopping a step at its timeout)
// ============================================================================

//! `cargo xtask ci`: what CI runs, without the push, and what CI runs, full
//! stop (D533).
//!
//! The commands live here, not in the workflow. Each CI job installs what
//! its lanes need, restores its cache and runs
//! `cargo --locked xtask ci --strict <lanes>`; a developer runs the same
//! lanes with the same arguments. So the list of commands, their flags and
//! the per-platform exclusions are written once, in Rust, and a change to
//! them is a change to both.
//!
//! The lanes, and the CI job that runs each:
//!
//! | lane | what | CI job |
//! |---|---|---|
//! | `fmt` | `cargo fmt --all -- --check` | `rustfmt` |
//! | `lint` | Linux: actionlint over the workflows and shellcheck over the `.sh` scripts; Windows: PSScriptAnalyzer over the `.ps1` scripts (D541) | `rustfmt`, `windows` |
//! | `check` | clippy `-D warnings` over the workspace; on Linux also `strobe-io`, `strobe-audio`, `strobe-shadertoy`, `strobe-llm`, `strobe-forge` and `strobe-output` each without its default feature, `strobe-web` and `strobe-gfx` for `wasm32-unknown-unknown` (D544, D552), rustdoc with `-D warnings`, and the Windows cross-check (D541); on macOS the portable crates only | each platform job |
//! | `test` | `cargo test --workspace --all-features`; on macOS the portable crates | `linux-test` and `windows-test`, each a `--shard` of it (D1361); `macos` |
//! | `deny` | `cargo deny --locked check` | `cargo-deny` |
//! | `generated` | the changelog, release-notes, icon and credits checks | `changelog` |
//! | `render` | Linux: the app on Xvfb, auto-controls on a window context, the scene library in both GLSL dialects, the corpus gate (D534) | `linux` |
//! | `build` | Windows: the `release-fast` binaries, and with `--shipping` the fat-LTO `release` ones | `windows` |
//! | `package` | Windows: the release zip from that build, unpacked outside the checkout and checked (D537) | `windows` |
//! | `site` | the website (D552): `npm ci`, lint, typecheck and unit tests, the static build with the wasm engine (`wasm-bindgen` at Cargo.lock's version), and Playwright in Chromium: the whole suite (axe, overflow, navigation, release, console), then `/play` alone | `site` |
//! | `conventions` | `cargo test -p strobe-conventions` | `docs` (a docs-only pull request) |
//!
//! `all` (the default) is `fmt lint check test deny generated render build package site`:
//! every lane this host's CI job runs, plus the cheap shared ones.
//! `doctor` runs nothing and lists, for the lanes named (or all of them),
//! what this machine would run, what does not apply here, and what is
//! missing and how to get it.
//!
//! **A step that cannot run is one of two things.** *Not here*: the lane
//! does not apply to this host (the Xvfb render outside Linux), as in CI,
//! where the job for that host does not run it either. *Missing*: it
//! applies, but a prerequisite is absent (`cargo-deny`, the Windows
//! target, `xvfb-run`). Without `--strict` a missing step is reported as
//! such and the run ends with "partial", never with "CI should agree";
//! with `--strict` (what CI passes) it is a failure, so a runner image
//! that lost a tool fails the job instead of quietly checking less.
//!
//! `--strict` also snapshots `git status` before the first step and fails
//! if the tree differs after the last: a check that rewrote a generated
//! file, or a build that touched a tracked one, is caught here. Every cargo
//! command that resolves dependencies passes `--locked`, so a `Cargo.lock`
//! that does not match the manifests fails rather than being repaired.
//!
//! It **stops at the first failure**: later steps usually fail for the same
//! reason, and a wall of clippy errors under a formatting failure buries
//! the line that matters. Steps marked informational (macOS's
//! whole-workspace clippy) report a failure without stopping or failing.
//! Long steps have a timeout of their own, so a window that never gets its
//! frames ends the step in minutes, not the job in hours.
//!
//! Environment: on Linux the tests run with `STROBE_REQUIRE_HEADLESS_GL=1`
//! (a missing Mesa EGL fails rather than letting every shader test skip
//! itself; `--allow-gl-skip` opts out). The test step sets
//! `STROBE_SKIP_LOG` (D249) and the summary counts the GPU tests that passed
//! by skipping. Tests that bind every interface run when `STROBE_TEST_LAN`
//! is set, which this sets on Linux and on any CI runner (`CI`), where no
//! firewall asks about it (D503). Under GitHub Actions the summary is also
//! written to the job's step summary.

use crate::{brand, changelog, credits, release_notes};
use anyhow::{Context as _, Result, bail};
use clap::{Args as ClapArgs, ValueEnum};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// The target the Windows cross-check type-checks for.
const WINDOWS_TARGET: &str = "x86_64-pc-windows-msvc";

/// The browser build's target (strobe-web, D524).
const WASM_TARGET: &str = "wasm32-unknown-unknown";

/// The environment variable that turns a missing headless GL driver from a
/// skip into a failure.
const REQUIRE_GL: &str = "STROBE_REQUIRE_HEADLESS_GL";

/// The file GPU tests record their skips in (`strobe_gfx::skip::LOG_VAR`).
const SKIP_LOG: &str = "STROBE_SKIP_LOG";

/// The environment variable that lets tests bind beyond loopback (D503).
const LAN_TESTS: &str = "STROBE_TEST_LAN";

/// The crates macOS cannot build yet: `strobe-gfx` has no CGL context, and
/// the rest depend on it (strobe-autocontrol renders to measure, strobe-web
/// is the scene player, strobe-forge renders to check). strobe-shadertoy's
/// tests render, so it is checked without them.
const NOT_ON_MACOS: [&str; 7] = [
    "strobe-gfx",
    "strobe-bench",
    "strobe-forge",
    "strobe-app",
    "strobe-autocontrol",
    "strobe-shadertoy",
    "strobe-web",
];

/// Options for `cargo xtask ci`.
#[derive(ClapArgs, Debug)]
pub(crate) struct Args {
    /// The lanes to run, in order. `all` (the default) is every lane CI
    /// runs on this kind of host; `doctor` lists instead of running.
    #[arg(value_enum)]
    lanes: Vec<Lane>,
    /// Fail when a step that applies here cannot run for want of a
    /// prerequisite, and when the tree changed during the run. CI passes it.
    #[arg(long)]
    strict: bool,
    /// In the `build` lane, also build the shipping `release` binaries (fat
    /// LTO, several minutes).
    #[arg(long)]
    shipping: bool,
    /// Do not require a headless GL driver on Linux; the renderer tests
    /// skip themselves instead of failing. CI never does this.
    #[arg(long)]
    allow_gl_skip: bool,
    /// Skip `cargo deny check` (it downloads the advisory database, so it
    /// needs a network connection).
    #[arg(long)]
    no_deny: bool,
    /// In the `test` lane, run the tests through cargo-nextest and the
    /// doctests through `cargo test --doc` (D535).
    #[arg(long)]
    nextest: bool,
    /// In the `test` lane, run one part of the tests, such as `1/2`, so CI
    /// can spread them over that many runners. Together the parts are every
    /// test once; the first also runs the doctests (D1361).
    #[arg(long, value_name = "N/OF", requires = "nextest")]
    shard: Option<Shard>,
}

/// One part of the test suite: `index` of `of`, counting from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shard {
    index: u32,
    of: u32,
}

impl std::str::FromStr for Shard {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let shard = text
            .split_once('/')
            .and_then(|(index, of)| {
                Some(Self {
                    index: index.parse().ok()?,
                    of: of.parse().ok()?,
                })
            })
            .ok_or_else(|| format!("`{text}` is not a part such as `1/2`"))?;
        if shard.index == 0 || shard.index > shard.of {
            return Err(format!("there is no part {} of {}", shard.index, shard.of));
        }
        Ok(shard)
    }
}

/// A named group of steps, matching a CI job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum Lane {
    /// Every lane below except `conventions`, which `test` covers.
    All,
    /// List what each lane would do on this machine, and run nothing.
    Doctor,
    /// rustfmt.
    Fmt,
    /// Clippy, with this host's exclusions and extra checks.
    Check,
    /// The test suite.
    Test,
    /// cargo-deny.
    Deny,
    /// The changelog, icon and credits checks.
    Generated,
    /// The app, auto-controls and scene library on a real GL driver (Linux).
    Render,
    /// The optimised binaries (Windows).
    Build,
    /// The release zip from the `release-fast` build, unpacked outside the
    /// checkout and checked (Windows, D537).
    Package,
    /// The conventions tests alone (links, decisions, known gaps).
    Conventions,
    /// The workflows and scripts: actionlint and shellcheck on Linux,
    /// PSScriptAnalyzer on Windows (D541).
    Lint,
    /// The website: its lint, types and unit tests, the static build with
    /// the wasm engine, and the browser smoke test of `/play` (D552).
    Site,
}

impl Lane {
    /// The lanes `all` stands for, in the order they run.
    const ALL: [Self; 10] = [
        Self::Fmt,
        Self::Lint,
        Self::Check,
        Self::Test,
        Self::Deny,
        Self::Generated,
        Self::Render,
        Self::Build,
        Self::Package,
        Self::Site,
    ];

    /// The name on the command line.
    fn label(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Doctor => "doctor",
            Self::Fmt => "fmt",
            Self::Check => "check",
            Self::Test => "test",
            Self::Deny => "deny",
            Self::Generated => "generated",
            Self::Render => "render",
            Self::Build => "build",
            Self::Package => "package",
            Self::Conventions => "conventions",
            Self::Lint => "lint",
            Self::Site => "site",
        }
    }
}

/// The kind of machine the lanes are planned for. CI has one job per kind,
/// and each lane does here what that job does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Host {
    Linux,
    Windows,
    MacOs,
    /// A BSD, say: the shared lanes run, the platform ones do not apply.
    Other,
}

impl Host {
    /// The host this binary was built for, which is the one it runs on.
    fn current() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Other
        }
    }
}

/// What a step does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    /// Run a program (cargo, or a wrapper such as `xvfb-run`) with these
    /// arguments and these extra environment variables.
    Run {
        program: String,
        args: Vec<String>,
        env: Vec<(&'static str, String)>,
    },
    /// The in-process changelog check.
    Changelog,
    /// The in-process release-notes check (D997).
    ReleaseNotes,
    /// The in-process icon check.
    Brand,
    /// The in-process package and package check (D537).
    Package,
    /// The in-process credits check.
    Credits,
    /// These files exist and are not empty.
    Nonempty(Vec<&'static str>),
    /// `git status` is what it was before the first step.
    CleanTree(String),
    /// The lane does not apply to this host, for this reason.
    NotHere(String),
    /// The step applies here but a prerequisite is missing: why, and the
    /// command that would fix it.
    Missing { why: String, fix: String },
    /// The step applies here and cannot be run as it should: it fails, for
    /// this reason, rather than pass having checked nothing.
    Fail(String),
}

/// One line of the plan.
#[derive(Debug)]
struct Step {
    /// The lane it belongs to.
    lane: Lane,
    /// A short name for the summary.
    name: &'static str,
    action: Action,
    /// How long it may run before it is killed and fails.
    timeout: Option<Duration>,
    /// A failure is reported but neither stops the run nor fails it.
    informational: bool,
}

impl Step {
    fn new(lane: Lane, name: &'static str, action: Action) -> Self {
        Self {
            lane,
            name,
            action,
            timeout: None,
            informational: false,
        }
    }

    fn timeout(mut self, minutes: u64) -> Self {
        self.timeout = Some(Duration::from_secs(minutes * 60));
        self
    }

    fn informational(mut self) -> Self {
        self.informational = true;
        self
    }
}

/// How one step ended.
#[derive(Debug)]
enum Outcome {
    Passed,
    Failed(String),
    /// An informational step failed.
    Warned(String),
    NotHere(String),
    Missing(String),
}

/// The facts about this machine the plan depends on, gathered once so the
/// plan itself is a pure function the tests can call.
#[derive(Debug, Clone)]
struct Machine {
    host: Host,
    /// The program that runs cargo (`$CARGO`, else `cargo`).
    cargo: String,
    /// `cargo deny --version` succeeds.
    deny: bool,
    /// The browser build's target is installed.
    wasm_target: bool,
    /// The program that runs npm (`npm.cmd` on Windows), when it runs.
    npm: Option<String>,
    /// `wasm-bindgen --version`'s version, when it is installed.
    wasm_bindgen: Option<String>,
    /// The wasm-bindgen version Cargo.lock pins, which the CLI must match.
    pinned_bindgen: Option<String>,
    /// The Windows target's standard library is installed.
    windows_target: bool,
    /// `cargo nextest --version` succeeds.
    nextest: bool,
    /// `xvfb-run` is on the path.
    xvfb: bool,
    /// `actionlint` is on the path.
    actionlint: bool,
    /// `shellcheck` is on the path.
    shellcheck: bool,
    /// PowerShell has the PSScriptAnalyzer module.
    script_analyzer: bool,
    /// The tracked shell scripts and PowerShell scripts, for the lint lane,
    /// or why git could not list them.
    scripts: Result<(Vec<String>, Vec<String>), String>,
    /// Running under CI (`CI` is set).
    ci: bool,
    /// The headless GL requirement was already set by the caller.
    require_gl_set: bool,
    /// `STROBE_TEST_LAN` was already set by the caller.
    lan_set: bool,
    /// Where the GPU tests log their skips.
    skip_log: PathBuf,
}

impl Machine {
    /// Looks at this machine.
    fn detect() -> Result<Self> {
        let host = Host::current();
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
        Ok(Self {
            host,
            deny: tool_works(&cargo, &["deny", "--version"]),
            windows_target: host != Host::Windows && target_installed(WINDOWS_TARGET),
            wasm_target: target_installed(WASM_TARGET),
            npm: {
                let npm = if host == Host::Windows {
                    "npm.cmd"
                } else {
                    "npm"
                };
                tool_works(npm, &["--version"]).then(|| npm.to_owned())
            },
            wasm_bindgen: tool_output("wasm-bindgen", &["--version"])
                .and_then(|out| out.split_whitespace().last().map(str::to_owned)),
            pinned_bindgen: std::fs::read_to_string(crate::workspace_root()?.join("Cargo.lock"))
                .ok()
                .and_then(|lock| locked_version(&lock, "wasm-bindgen")),
            nextest: tool_works(&cargo, &["nextest", "--version"]),
            xvfb: host == Host::Linux && tool_works("xvfb-run", &["--help"]),
            actionlint: host == Host::Linux && tool_works("actionlint", &["-version"]),
            shellcheck: host == Host::Linux && tool_works("shellcheck", &["--version"]),
            script_analyzer: host == Host::Windows
                && tool_works(
                    "powershell",
                    &[
                        "-NoProfile",
                        "-NonInteractive",
                        "-Command",
                        "if (Get-Module -ListAvailable PSScriptAnalyzer) { exit 0 } else { exit 1 }",
                    ],
                ),
            scripts: tracked(&crate::workspace_root()?, "*.sh")
                .and_then(|shell| Ok((shell, tracked(&crate::workspace_root()?, "*.ps1")?)))
                .map_err(|error| format!("{error:#}")),
            ci: std::env::var_os("CI").is_some(),
            require_gl_set: std::env::var_os(REQUIRE_GL).is_some(),
            lan_set: std::env::var_os(LAN_TESTS).is_some(),
            skip_log: crate::workspace_root()?
                .join("target")
                .join("test-skips.log"),
            cargo,
        })
    }
}

/// Runs the lanes asked for, or lists them for `doctor`.
pub(crate) fn run(args: &Args) -> Result<()> {
    let machine = Machine::detect()?;
    let doctor = args.lanes.contains(&Lane::Doctor);
    let lanes = expand(&args.lanes);
    let tree = if args.strict && !doctor {
        Some(git_status().context(
            "--strict compares `git status` before and after the run, and git did not answer",
        )?)
    } else {
        None
    };
    let steps = plan(&lanes, args, &machine, tree);
    if doctor {
        return report_doctor(&steps, args.strict);
    }
    if lanes.contains(&Lane::Test) {
        // A fresh log per run; a missing one is already fresh.
        let _ = std::fs::remove_file(&machine.skip_log);
    }
    if lanes.contains(&Lane::Render) {
        // A screenshot left by an earlier run must not pass for this one.
        for stale in SCREENSHOTS {
            // Absent already is as good as removed.
            let _ = std::fs::remove_file(stale);
        }
    }
    execute_all(&steps, args.strict, &machine)
}

/// `all` stands for its lanes, `doctor` for nothing (or for `all` when it is
/// alone), and nothing at all for `all`. Duplicates are dropped.
fn expand(asked: &[Lane]) -> Vec<Lane> {
    let named: Vec<Lane> = asked
        .iter()
        .copied()
        .filter(|lane| *lane != Lane::Doctor)
        .collect();
    let named = if named.is_empty() {
        vec![Lane::All]
    } else {
        named
    };
    let mut out: Vec<Lane> = Vec::new();
    for lane in named {
        let members: &[Lane] = if lane == Lane::All {
            &Lane::ALL
        } else {
            std::slice::from_ref(&lane)
        };
        for member in members {
            if !out.contains(member) {
                out.push(*member);
            }
        }
    }
    out
}

/// The screenshots the render lane's app smoke test must produce.
const SCREENSHOTS: [&str; 2] = ["target/ci-shot-control.png", "target/ci-shot-output.png"];

/// The ordered steps for these lanes on this machine.
fn plan(lanes: &[Lane], args: &Args, machine: &Machine, tree: Option<String>) -> Vec<Step> {
    let mut steps = Vec::new();
    for lane in lanes {
        match lane {
            Lane::All | Lane::Doctor => {}
            Lane::Fmt => steps.push(Step::new(
                *lane,
                "rustfmt",
                cargo(machine, &["fmt", "--all", "--", "--check"]),
            )),
            Lane::Check => check_lane(&mut steps, machine),
            Lane::Test => steps.extend(test_steps(args, machine)),
            Lane::Deny => steps.push(Step::new(
                *lane,
                "cargo-deny",
                if args.no_deny {
                    Action::NotHere("--no-deny".to_owned())
                } else if machine.deny {
                    // `--locked` is cargo-deny's global flag: its metadata
                    // step must not rewrite a stale lockfile either.
                    cargo(machine, &["deny", "--locked", "check"])
                } else {
                    Action::Missing {
                        why: "cargo-deny is not installed".to_owned(),
                        fix: "cargo install cargo-deny --locked".to_owned(),
                    }
                },
            )),
            Lane::Generated => {
                steps.push(Step::new(*lane, "changelog", Action::Changelog));
                steps.push(Step::new(*lane, "release notes", Action::ReleaseNotes));
                steps.push(Step::new(*lane, "brand", Action::Brand));
                steps.push(Step::new(*lane, "credits", Action::Credits));
            }
            Lane::Render => render_lane(&mut steps, args, machine),
            Lane::Build => build_lane(&mut steps, args, machine),
            Lane::Package => package_lane(&mut steps, machine),
            Lane::Lint => lint_lane(&mut steps, machine),
            Lane::Site => site_lane(&mut steps, machine),
            Lane::Conventions => steps.push(Step::new(
                *lane,
                "conventions",
                cargo(machine, &["test", "--locked", "-p", "strobe-conventions"]),
            )),
        }
    }
    if let Some(before) = tree {
        steps.push(Step::new(
            Lane::All,
            "clean tree",
            Action::CleanTree(before),
        ));
    }
    steps
}

/// `cargo <args>`, with no extra environment.
fn cargo(machine: &Machine, args: &[&str]) -> Action {
    Action::Run {
        program: machine.cargo.clone(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        env: Vec::new(),
    }
}

/// `cargo <args>` under `xvfb-run` on a virtual screen of this size, or
/// missing without `xvfb-run`.
fn under_xvfb(
    machine: &Machine,
    screen: &str,
    args: &[&str],
    env: Vec<(&'static str, String)>,
) -> Action {
    if !machine.xvfb {
        return Action::Missing {
            why: "xvfb-run is not installed".to_owned(),
            fix: "sudo apt-get install -y xvfb".to_owned(),
        };
    }
    let mut full = vec![
        "-a".to_owned(),
        "-s".to_owned(),
        format!("-screen 0 {screen}"),
        machine.cargo.clone(),
    ];
    full.extend(args.iter().map(|arg| (*arg).to_owned()));
    Action::Run {
        program: "xvfb-run".to_owned(),
        args: full,
        env,
    }
}

/// `--exclude <crate>` for every crate macOS cannot build.
fn macos_excludes() -> Vec<&'static str> {
    NOT_ON_MACOS
        .iter()
        .flat_map(|krate| ["--exclude", *krate])
        .collect()
}

/// Clippy, and on Linux the two extra configurations CI checks there.
fn check_lane(steps: &mut Vec<Step>, machine: &Machine) {
    const LANE: Lane = Lane::Check;
    const DENY: [&str; 3] = ["--", "-D", "warnings"];
    let mut clippy = vec!["clippy", "--locked", "--workspace"];
    if machine.host == Host::MacOs {
        // macOS is a later target: the blocking tier is every crate with no
        // GL context in it, so the port is not made harder by drift.
        clippy.extend(macos_excludes());
    }
    clippy.extend(["--all-targets", "--all-features"]);
    clippy.extend(DENY);
    steps.push(Step::new(LANE, "clippy", cargo(machine, &clippy)));

    if machine.host == Host::MacOs {
        let mut shadertoy = vec![
            "clippy",
            "--locked",
            "-p",
            "strobe-shadertoy",
            "--lib",
            "--bins",
            "--all-features",
        ];
        shadertoy.extend(DENY);
        steps.push(Step::new(
            LANE,
            "clippy shadertoy",
            cargo(machine, &shadertoy),
        ));
        // Allowed to fail: its log is the running list of what the CGL port
        // has left. When it goes green, drop the exclusions above.
        let mut whole = vec![
            "clippy",
            "--locked",
            "--workspace",
            "--all-targets",
            "--all-features",
        ];
        whole.extend(DENY);
        steps.push(Step::new(LANE, "clippy whole", cargo(machine, &whole)).informational());
    }

    // Each crate built the way a build without its default feature uses it,
    // which `--all-features` never does, so feature unification cannot hide
    // a missing `cfg` or dead code only the feature reads (D541). Linux
    // only: the same Rust on every host, and one is enough.
    // - strobe-io without `midi`: a show machine with no MIDI device layer.
    // - strobe-audio without `capture`: pure DSP, as the browser build and
    //   the offline tuning harness use it.
    // - strobe-shadertoy without `net`: conversion and analysis only, as
    //   the auto-controls crate uses it.
    // - strobe-llm without `net`: the types and the trait, no HTTP client
    //   (D1284).
    // - strobe-forge without `llm`: `check` and the loop with no HTTP
    //   client, as the Windows cross-check builds it (D562).
    // - strobe-output without `ndi`: a build that must not carry the NDI
    //   dependency, whose library once failed to compile without it.
    for (name, krate) in [
        ("clippy no-midi", "strobe-io"),
        ("clippy no-capture", "strobe-audio"),
        ("clippy no-net", "strobe-shadertoy"),
        ("clippy no-llm-net", "strobe-llm"),
        ("clippy no-llm", "strobe-forge"),
        ("clippy no-ndi", "strobe-output"),
    ] {
        let mut alone = vec![
            "clippy",
            "--locked",
            "-p",
            krate,
            "--no-default-features",
            "--all-targets",
        ];
        alone.extend(DENY);
        steps.push(Step::new(
            LANE,
            name,
            if machine.host == Host::Linux {
                cargo(machine, &alone)
            } else {
                Action::NotHere("Linux only; CI's Linux job runs it".to_owned())
            },
        ));
    }

    // strobe-gfx without `native` has one intended configuration, the
    // browser's (D524): strobe-web for wasm32, which takes the renderer and
    // the DSP alone. Clippy over that, so a native-only call in the shared
    // renderer fails here rather than in the website's deploy (D544).
    // strobe-gfx is named as well as reached (D552): clippy lints a
    // workspace member it compiles on the way, but naming it says so, and
    // `--no-default-features` is what keeps `native` off for it.
    let mut wasm = vec![
        "clippy",
        "--locked",
        "-p",
        "strobe-web",
        "-p",
        "strobe-gfx",
        "--no-default-features",
        "--target",
        WASM_TARGET,
    ];
    wasm.extend(DENY);
    steps.push(Step::new(
        LANE,
        "clippy wasm",
        match machine.host {
            Host::Linux if machine.wasm_target => cargo(machine, &wasm),
            Host::Linux => Action::Missing {
                why: format!("the {WASM_TARGET} standard library is not installed"),
                fix: format!("rustup target add {WASM_TARGET}"),
            },
            Host::Windows | Host::MacOs | Host::Other => {
                Action::NotHere("Linux only; CI's Linux job runs it".to_owned())
            }
        },
    ));

    // The documentation builds without a warning: a broken intra-doc link
    // or a malformed code block fails here, which the Markdown checks in
    // strobe-conventions cannot see (D541). These are an application's
    // internal docs, so private items are documented and a public item's
    // link to a private one is fine. Linux only, as above.
    steps.push(Step::new(
        LANE,
        "rustdoc",
        if machine.host == Host::Linux {
            Action::Run {
                program: machine.cargo.clone(),
                args: [
                    "doc",
                    "--locked",
                    "--workspace",
                    "--no-deps",
                    "--all-features",
                    "--document-private-items",
                ]
                .iter()
                .map(|arg| (*arg).to_owned())
                .collect(),
                env: vec![(
                    "RUSTDOCFLAGS",
                    "-D warnings -A rustdoc::private_intra_doc_links".to_owned(),
                )],
            }
        } else {
            Action::NotHere("Linux only; CI's Linux job runs it".to_owned())
        },
    ));

    // strobe-script is excluded: rquickjs compiles QuickJS's C sources,
    // which needs MSVC and the Windows SDK. strobe-app depends on it, so
    // cargo would build it anyway (its Windows branches are `cfg!` values,
    // type-checked on every host). strobe-shadertoy, strobe-llm and
    // strobe-forge are checked by the next step without `net` and `llm`,
    // whose TLS (aws-lc-rs) compiles C for MSVC (D110, D562, D867). A Windows host checks all of them
    // natively.
    let mut cross = vec![
        "clippy",
        "--locked",
        "--workspace",
        "--exclude",
        "strobe-script",
        "--exclude",
        "strobe-app",
        "--exclude",
        "strobe-shadertoy",
        "--exclude",
        "strobe-forge",
        "--exclude",
        "strobe-llm",
        "--all-targets",
        "--all-features",
        "--target",
        WINDOWS_TARGET,
    ];
    cross.extend(DENY);
    let mut cross_shadertoy = vec![
        "clippy",
        "--locked",
        "-p",
        "strobe-shadertoy",
        "-p",
        "strobe-forge",
        "-p",
        "strobe-llm",
        "--no-default-features",
        "--all-targets",
        "--target",
        WINDOWS_TARGET,
    ];
    cross_shadertoy.extend(DENY);
    for (name, args) in [
        ("windows clippy", cross),
        ("windows shadertoy", cross_shadertoy),
    ] {
        let action = match machine.host {
            Host::Windows => Action::NotHere(format!(
                "the host is {WINDOWS_TARGET}, so `clippy` already checked it natively"
            )),
            Host::Linux if machine.windows_target => cargo(machine, &args),
            Host::Linux => Action::Missing {
                why: format!("the {WINDOWS_TARGET} standard library is not installed"),
                fix: format!("rustup target add {WINDOWS_TARGET}"),
            },
            Host::MacOs | Host::Other => {
                Action::NotHere("CI's Linux job runs the Windows cross-check".to_owned())
            }
        };
        steps.push(Step::new(LANE, name, action));
    }
}

/// The test suite, with this host's exclusions and environment: one
/// `cargo test`, or with `--nextest` the tests through cargo-nextest and
/// the doctests (which nextest does not run) through `cargo test --doc`
/// (D535). With `--shard` nextest runs its part of the tests and the first
/// shard the doctests (D1361).
fn test_steps(args: &Args, machine: &Machine) -> Vec<Step> {
    let mut env: Vec<(&'static str, String)> = Vec::new();
    if machine.host == Host::Linux && !args.allow_gl_skip && !machine.require_gl_set {
        env.push((REQUIRE_GL, "1".to_owned()));
    }
    if (machine.host == Host::Linux || machine.ci) && !machine.lan_set {
        env.push((LAN_TESTS, "1".to_owned()));
    }
    env.push((SKIP_LOG, machine.skip_log.display().to_string()));
    let scope = |mut command: Vec<&'static str>| {
        command.extend(["--locked", "--workspace"]);
        if machine.host == Host::MacOs {
            command.extend(macos_excludes());
        }
        command.push("--all-features");
        command
    };
    let step = |name: &'static str, command: Vec<&'static str>| {
        Step::new(
            Lane::Test,
            name,
            Action::Run {
                program: machine.cargo.clone(),
                args: command.iter().map(|arg| (*arg).to_owned()).collect(),
                env: env.clone(),
            },
        )
        .timeout(45)
    };
    if !args.nextest {
        return vec![step("test", scope(vec!["test"]))];
    }
    let nextest = if machine.nextest {
        let mut run = scope(vec!["nextest", "run"]);
        // The `ci` profile in .config/nextest.toml: every failure, and a
        // JUnit file under target/nextest/ci/.
        if machine.ci {
            run.extend(["--profile", "ci"]);
        }
        let mut nextest = step("nextest", run);
        // `slice` deals the tests of all the binaries out in turn, so the
        // shards differ by at most one test and none is in two or in none.
        if let (Some(shard), Action::Run { args, .. }) = (args.shard, &mut nextest.action) {
            args.push("--partition".to_owned());
            args.push(format!("slice:{}/{}", shard.index, shard.of));
        }
        nextest
    } else {
        Step::new(
            Lane::Test,
            "nextest",
            Action::Missing {
                why: "cargo-nextest is not installed".to_owned(),
                fix: "cargo install cargo-nextest --locked".to_owned(),
            },
        )
    };
    let doctests = match args.shard {
        Some(shard) if shard.index > 1 => Step::new(
            Lane::Test,
            "doctests",
            Action::NotHere(format!("shard 1 of {} runs them", shard.of)),
        ),
        Some(_) | None => {
            let mut doc = scope(vec!["test"]);
            doc.push("--doc");
            step("doctests", doc)
        }
    };
    vec![nextest, doctests]
}

/// Linux's real-driver checks: the app on a virtual display, the window
/// half of the auto-controls tests, and the scene library in both dialects.
fn render_lane(steps: &mut Vec<Step>, args: &Args, machine: &Machine) {
    const LANE: Lane = Lane::Render;
    if machine.host != Host::Linux {
        steps.push(Step::new(
            LANE,
            "render",
            Action::NotHere("Linux only: Mesa's EGL and Xvfb; CI's Linux job runs it".to_owned()),
        ));
        return;
    }
    // Starts the real app on a virtual X display, renders frames on both
    // windows through one shared GL context, and reads them back to PNGs.
    // A window that never gets its frames waits rather than fails, so this
    // and the next step have timeouts of their own.
    steps.push(
        Step::new(
            LANE,
            "app smoke",
            under_xvfb(
                machine,
                "1920x1080x24",
                &[
                    "run",
                    "--locked",
                    "-p",
                    "strobe-app",
                    "--",
                    "--scene",
                    "01",
                    "--screenshot",
                    "target/ci-shot",
                    "--frames",
                    "10",
                ],
                Vec::new(),
            ),
        )
        .timeout(15),
    );
    steps.push(Step::new(
        LANE,
        "app screenshots",
        Action::Nonempty(SCREENSHOTS.to_vec()),
    ));
    // The CLI scores a scene on an EGL device and on a hidden window, and
    // the two reports must match (D140). The plain test step has no
    // display, so it skips these.
    let mut window_env = vec![("STROBE_REQUIRE_WINDOW_GL", "1".to_owned())];
    if !args.allow_gl_skip {
        window_env.push((REQUIRE_GL, "1".to_owned()));
    }
    steps.push(
        Step::new(
            LANE,
            "auto-controls window",
            under_xvfb(
                machine,
                "1280x720x24",
                &[
                    "test",
                    "--locked",
                    "-p",
                    "strobe-autocontrol",
                    "--test",
                    "window",
                ],
                window_env,
            ),
        )
        .timeout(15),
    );
    // Every scene in the library, headless, once per dialect, frames kept
    // for review. A scene that fails to compile in either dialect fails
    // the step. `release-fast`: the frames are the renderer's, and fat LTO
    // only costs build time here (D504). The desktop run also times every
    // scene at half scale, so `results.md` carries the render-scale sweep
    // on llvmpipe beside the 1080 Ti's and the T480's (D-06); its frames
    // and contact sheet stay the full-scale ones.
    for (name, extra) in [
        (
            "scenes desktop",
            &["--scales", "1,0.5", "--out", "target/bench"][..],
        ),
        (
            "scenes gles",
            &["--api", "gles", "--out", "target/bench-gles"][..],
        ),
    ] {
        let mut bench = vec![
            "run",
            "--locked",
            "--profile",
            "release-fast",
            "-p",
            "strobe-bench",
            "--",
            "--size",
            "640x360",
            "--frames",
            "10",
            "--warmup",
            "60",
        ];
        bench.extend(extra);
        steps.push(Step::new(LANE, name, cargo(machine, &bench)).timeout(20));
    }
    // The corpus gate (D534): the fixtures and the library loaded the way
    // the app loads them, scripts included, compared with their committed
    // expectations and baseline frames. The bench above runs no scripts, so
    // this is what notices a scene whose uniforms only its script makes.
    // The dev profile: the app smoke above already built strobe-app there,
    // so this costs a link, and correctness does not need opt-level 3.
    for (name, library, expect, out) in [
        (
            "corpus fixtures",
            GATE_FIXTURES,
            GATE_FIXTURES_EXPECT,
            "target/corpus-gate/fixtures",
        ),
        (
            "corpus library",
            "scenes",
            GATE_LIBRARY_EXPECT,
            "target/corpus-gate/library",
        ),
    ] {
        steps.push(
            Step::new(
                LANE,
                name,
                cargo(
                    machine,
                    &[
                        "run",
                        "--locked",
                        "-p",
                        "strobe-app",
                        "--bin",
                        "strobe-corpus",
                        "--",
                        "--library",
                        library,
                        "--expect",
                        expect,
                        "--out",
                        out,
                    ],
                ),
            )
            .timeout(20),
        );
    }
}

/// The corpus gate's fixture scenes and the expectations for them and for
/// the scene library (D534).
const GATE_FIXTURES: &str = "crates/strobe-app/tests/corpus-gate/fixtures";
const GATE_FIXTURES_EXPECT: &str = "crates/strobe-app/tests/corpus-gate/fixtures.json";
const GATE_LIBRARY_EXPECT: &str = "crates/strobe-app/tests/corpus-gate/library.json";

/// The optimised binaries on the shipping platform.
fn build_lane(steps: &mut Vec<Step>, args: &Args, machine: &Machine) {
    const LANE: Lane = Lane::Build;
    if machine.host != Host::Windows {
        steps.push(Step::new(
            LANE,
            "build",
            Action::NotHere(
                "Windows only, the shipping platform; CI's Windows job runs it".to_owned(),
            ),
        ));
        return;
    }
    // Proves the binaries compile and link with `panic = "abort"` and
    // opt-level 3. A pull request builds `release-fast` (no fat LTO); the
    // shipping build runs on master and for a release (D504). `--timings`
    // leaves cargo's report of where the build's time went in
    // target/cargo-timings/, which CI uploads (D535).
    steps.push(
        Step::new(
            LANE,
            "release-fast",
            cargo(
                machine,
                &[
                    "build",
                    "--locked",
                    "--profile",
                    "release-fast",
                    "--workspace",
                    "--bins",
                    "--timings",
                ],
            ),
        )
        .timeout(40),
    );
    if args.shipping {
        steps.push(
            Step::new(
                LANE,
                "release",
                cargo(
                    machine,
                    &[
                        "build",
                        "--locked",
                        "--release",
                        "--workspace",
                        "--bins",
                        "--timings",
                    ],
                ),
            )
            .timeout(40),
        );
    }
}

/// The package a release would ship, built from the `build` lane's
/// `release-fast` output and checked as a user would get it (D537).
fn package_lane(steps: &mut Vec<Step>, machine: &Machine) {
    const LANE: Lane = Lane::Package;
    if machine.host != Host::Windows {
        steps.push(Step::new(
            LANE,
            "package",
            Action::NotHere("Windows only: the package is a Windows package".to_owned()),
        ));
        return;
    }
    // A dev build fetches ANGLE in strobe-gfx's build script; CI turns that
    // off (`CI`), so the lane fetches it, from the same pinned manifest.
    steps.push(
        Step::new(
            LANE,
            "fetch angle",
            Action::Run {
                program: "powershell".to_owned(),
                args: [
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                    "scripts/fetch-angle.ps1",
                    "-Profile",
                    "release-fast",
                ]
                .iter()
                .map(|arg| (*arg).to_owned())
                .collect(),
                env: Vec::new(),
            },
        )
        .timeout(15),
    );
    steps.push(Step::new(LANE, "package", Action::Package));
}

/// Builds the `release-fast` package into `target/dist` and checks it.
fn package_and_check() -> Result<()> {
    use crate::package::{CheckArgs, PackageArgs, Scratch, check, package};
    let out = crate::workspace_root()?.join("target").join("dist");
    let (zip, symbols) = package(&PackageArgs::for_lane("release-fast", out))?;
    let work = Scratch::new("ci-package")?;
    let checked = check(&CheckArgs::new(zip, Some(symbols)), work.path())?;
    for line in &checked.passed {
        println!("    ok  {line}");
    }
    if checked.problems.is_empty() {
        return Ok(());
    }
    bail!("{}", checked.problems.join("; "))
}

/// Runs every step in order, stops at the first failure, and summarises.
fn execute_all(steps: &[Step], strict: bool, machine: &Machine) -> Result<()> {
    let total = steps.len();
    let started = Instant::now();
    let mut results: Vec<(&Step, Outcome, Duration)> = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        println!(
            "\n==> [{}/{total}] {} {}: {}",
            index + 1,
            step.lane.label(),
            step.name,
            describe(&step.action)
        );
        let step_started = Instant::now();
        let outcome = match execute(&step.action, step.timeout, strict) {
            Outcome::Failed(why) if step.informational => Outcome::Warned(why),
            other @ (Outcome::Passed
            | Outcome::Failed(_)
            | Outcome::Warned(_)
            | Outcome::NotHere(_)
            | Outcome::Missing(_)) => other,
        };
        let stop = matches!(outcome, Outcome::Failed(_));
        results.push((step, outcome, step_started.elapsed()));
        if stop {
            break;
        }
    }

    let mut summary = format!(
        "==> summary ({:.1}s){}\n",
        started.elapsed().as_secs_f32(),
        if strict { ", strict" } else { "" }
    );
    let mut failure: Option<String> = None;
    let mut missing = 0;
    for (step, outcome, took) in &results {
        let seconds = took.as_secs_f32();
        let name = format!("{} {}", step.lane.label(), step.name);
        let line = match outcome {
            Outcome::Passed => format!("    ok       {name:<28} {seconds:>6.1}s"),
            Outcome::NotHere(why) => format!("    n/a      {name:<28} {why}"),
            Outcome::Missing(why) => {
                missing += 1;
                format!("    MISSING  {name:<28} {why}")
            }
            Outcome::Warned(why) => {
                format!("    warning  {name:<28} {seconds:>6.1}s (informational) {why}")
            }
            Outcome::Failed(why) => {
                failure = Some(format!("{name}: {why}"));
                format!("    FAILED   {name:<28} {seconds:>6.1}s")
            }
        };
        let _ = writeln!(summary, "{line}");
    }
    let not_run = total.saturating_sub(results.len());
    if failure.is_some() && not_run > 0 {
        let _ = writeln!(summary, "    not run  {not_run} step(s) after the failure");
    }
    if let Some(skips) = skips_for(steps, &machine.skip_log) {
        summary.push_str(&skips);
    }
    println!("\n{summary}");
    step_summary(&summary);
    if let Some(why) = failure {
        bail!("CI would fail at `{why}`");
    }
    if missing > 0 {
        println!(
            "PARTIAL: {missing} step(s) could not run here for want of a prerequisite (MISSING above), so this is less than CI checks. `--strict` makes that a failure; `cargo xtask ci doctor` lists the fixes."
        );
    } else {
        println!("All {total} steps passed or do not apply to this host. CI should agree.");
    }
    Ok(())
}

/// Appends the summary to the GitHub Actions job summary, when there is one.
fn step_summary(summary: &str) {
    let Some(path) = std::env::var_os("GITHUB_STEP_SUMMARY") else {
        return;
    };
    let text = format!("```text\n{summary}```\n");
    // The console has the same text; a summary that cannot be written is not
    // a reason to fail checks that passed.
    let appended = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, text.as_bytes()));
    if let Err(error) = appended {
        eprintln!("note: could not write the job summary: {error}");
    }
}

/// The skip note for a run of `steps`: none unless the run tested, since
/// the log is cleared only when the test lane runs and an older one is
/// another run's.
fn skips_for(steps: &[Step], log: &Path) -> Option<String> {
    steps
        .iter()
        .any(|step| step.lane == Lane::Test)
        .then(|| skips_note(log))
        .flatten()
}

/// How many tests skipped and why, from the log the GPU tests wrote
/// (`test\treason` per line), or nothing when none did. A skipped test
/// passed the harness, so this is the only place the difference shows.
fn skips_note(log: &Path) -> Option<String> {
    let text = std::fs::read_to_string(log).ok()?;
    let mut by_reason: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let (test, reason) = line.split_once('\t').unwrap_or((line, ""));
        // The error text after the reason's first parenthesis varies by
        // driver; the reason before it is what groups.
        let reason = reason.split(" (").next().unwrap_or(reason).to_owned();
        by_reason.entry(reason).or_default().insert(test.to_owned());
    }
    let tests: BTreeSet<&String> = by_reason.values().flatten().collect();
    if tests.is_empty() {
        return None;
    }
    let mut out = format!(
        "    note     {} test(s) passed by skipping, not by running (see {}):\n",
        tests.len(),
        log.display()
    );
    for (reason, tests) in &by_reason {
        let _ = writeln!(out, "               {:>3} {reason}", tests.len());
    }
    Some(out)
}

/// `cargo xtask ci doctor`: what each step would do here.
fn report_doctor(steps: &[Step], strict: bool) -> Result<()> {
    let mut missing = 0;
    for step in steps {
        let name = format!("{} {}", step.lane.label(), step.name);
        match &step.action {
            Action::NotHere(why) => println!("n/a      {name:<28} {why}"),
            Action::Missing { why, fix } => {
                missing += 1;
                println!("MISSING  {name:<28} {why}: `{fix}`");
            }
            Action::Fail(why) => {
                missing += 1;
                println!("BROKEN   {name:<28} {why}");
            }
            Action::Run { .. }
            | Action::Changelog
            | Action::ReleaseNotes
            | Action::Brand
            | Action::Credits
            | Action::Package
            | Action::Nonempty(_)
            | Action::CleanTree(_) => println!("ready    {name:<28} {}", describe(&step.action)),
        }
    }
    if missing == 0 {
        println!("\nEverything that applies to this host can run here.");
        return Ok(());
    }
    println!("\n{missing} step(s) cannot run here until a prerequisite is installed or fixed.");
    if strict {
        bail!("{missing} prerequisite(s) missing");
    }
    Ok(())
}

/// The command a step runs, as the line printed above its output.
fn describe(action: &Action) -> String {
    match action {
        Action::Run { program, args, env } => {
            let vars: String = env.iter().map(|(k, v)| format!("{k}={v} ")).collect();
            let program = Path::new(program)
                .file_stem()
                .map_or_else(|| program.clone(), |s| s.to_string_lossy().into_owned());
            format!("{vars}{program} {}", args.join(" "))
        }
        Action::Changelog => "cargo xtask changelog --check".to_owned(),
        Action::ReleaseNotes => "cargo xtask release-notes --check".to_owned(),
        Action::Brand => "cargo xtask brand --check".to_owned(),
        Action::Credits => "cargo xtask credits --check".to_owned(),
        Action::Package => {
            "cargo xtask package --profile release-fast --out target/dist, then package-check"
                .to_owned()
        }
        Action::Nonempty(files) => format!("non-empty: {}", files.join(", ")),
        Action::CleanTree(_) => "git status is what it was before the run".to_owned(),
        Action::NotHere(why) => format!("does not apply here ({why})"),
        Action::Missing { why, fix } => format!("missing: {why} (`{fix}`)"),
        Action::Fail(why) => format!("fails: {why}"),
    }
}

/// Runs one step.
fn execute(action: &Action, timeout: Option<Duration>, strict: bool) -> Outcome {
    let checked = |result: Result<()>| match result {
        Ok(()) => Outcome::Passed,
        Err(error) => Outcome::Failed(format!("{error:#}")),
    };
    match action {
        Action::NotHere(why) => Outcome::NotHere(why.clone()),
        Action::Missing { why, fix } if strict => {
            Outcome::Failed(format!("missing prerequisite: {why} (`{fix}`)"))
        }
        Action::Missing { why, fix } => Outcome::Missing(format!("{why} (`{fix}`)")),
        Action::Fail(why) => Outcome::Failed(why.clone()),
        Action::Changelog => checked(changelog::run(true, None)),
        Action::ReleaseNotes => checked(release_notes::check_all(None)),
        Action::Brand => checked(brand::run(true)),
        Action::Credits => checked(credits::run(true, None)),
        Action::Package => checked(package_and_check()),
        Action::Nonempty(files) => {
            let empty: Vec<&str> = files
                .iter()
                .copied()
                .filter(|file| std::fs::metadata(file).map_or(true, |m| m.len() == 0))
                .collect();
            if empty.is_empty() {
                Outcome::Passed
            } else {
                Outcome::Failed(format!("missing or empty: {}", empty.join(", ")))
            }
        }
        Action::CleanTree(before) => match git_status() {
            Ok(after) if after == *before => Outcome::Passed,
            Ok(after) => Outcome::Failed(format!(
                "the run changed the tree; before:\n{before}\nafter:\n{after}"
            )),
            Err(error) => Outcome::Failed(format!("{error:#}")),
        },
        Action::Run { program, args, env } => {
            let mut command = program_command(program);
            command.args(args);
            for (key, value) in env {
                command.env(key, value);
            }
            match command.spawn() {
                Ok(child) => wait(child, timeout, program),
                Err(error) => Outcome::Failed(format!("could not start {program}: {error}")),
            }
        }
    }
}

/// Waits for a step's process, killing it at its timeout.
fn wait(mut child: Child, timeout: Option<Duration>, program: &str) -> Outcome {
    const POLL: Duration = Duration::from_millis(200);
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Outcome::Passed,
            Ok(Some(status)) => return Outcome::Failed(format!("{program} exited with {status}")),
            Ok(None) => {}
            Err(error) => return Outcome::Failed(format!("could not wait for {program}: {error}")),
        }
        if let Some(limit) = timeout
            && started.elapsed() > limit
        {
            // Killed because it ran too long, with whatever it started
            // (Xvfb under xvfb-run, the test binary under cargo); the
            // failure says so whether or not the kill itself worked.
            crate::process::kill_tree(&mut child);
            return Outcome::Failed(format!(
                "{program} ran past its {} minute timeout and was stopped",
                limit.as_secs() / 60
            ));
        }
        std::thread::sleep(POLL);
    }
}

/// The tree's state to compare: `git status --porcelain`, and a hash of
/// each listed file's content, so a step that rewrites a file that was
/// already dirty (same status line, new content) is seen.
fn git_status() -> Result<String> {
    let run = |args: &[&str]| -> Result<String> {
        let output = Command::new("git")
            .args(args)
            .output()
            .context("failed to run git")?;
        if !output.status.success() {
            bail!(
                "git {} failed: {}",
                args.first().copied().unwrap_or_default(),
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    };
    let porcelain = run(&["status", "--porcelain=v1", "--untracked-files=all"])?;
    // Porcelain paths are relative to the repository's root.
    let root = PathBuf::from(run(&["rev-parse", "--show-toplevel"])?.trim());
    Ok(tree_state(&porcelain, |path| {
        std::fs::read(root.join(path)).ok()
    }))
}

/// `porcelain` with a content hash after each line; `read` gives a file's
/// bytes, or none when it is gone (a deleted file has no content to hash).
fn tree_state(porcelain: &str, read: impl Fn(&str) -> Option<Vec<u8>>) -> String {
    use std::hash::{Hash, Hasher};
    let mut out = String::new();
    for line in porcelain.lines() {
        // `XY path`, or `XY old -> new` for a rename: the content is the new path's.
        let path = line.get(3..).unwrap_or_default();
        let path = path.rsplit(" -> ").next().unwrap_or(path);
        let path = path.trim_matches('"');
        let mut hasher = std::hash::DefaultHasher::new();
        read(path).hash(&mut hasher);
        out.push_str(&format!("{line} #{:016x}\n", hasher.finish()));
    }
    out
}

/// Whether `triple`'s standard library is installed.
fn target_installed(triple: &str) -> bool {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    Command::new(rustc)
        .args(["--print", "target-libdir", "--target", triple])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .is_some_and(|dir| Path::new(dir.trim()).is_dir())
}

/// The tracked files in the repository at `root` matching a git pathspec
/// glob, such as `*.sh`, or why git could not say. An error, not an empty
/// list: the lint lane linted nothing and passed when git failed (R-09).
fn tracked(root: &Path, glob: &str) -> Result<Vec<String>> {
    tracked_with(root, glob, &[])
}

/// [`tracked`] with extra environment for git, for tests.
fn tracked_with(root: &Path, glob: &str, env: &[(&str, &Path)]) -> Result<Vec<String>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .envs(env.iter().copied())
        .args(["ls-files", "--", glob])
        .output()
        .context("failed to run git")?;
    if !output.status.success() {
        bail!(
            "`git ls-files -- {glob}` failed in {}: {}",
            root.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_owned)
        .collect())
}

/// The PowerShell that lints the `.ps1` files in `files` (each already a
/// quoted PowerShell string), prints what it found and exits 1 if anything.
///
/// Each file is parsed first with PowerShell's own parser. PSScriptAnalyzer
/// reports a parse error only when `-Severity` is not given or names
/// `ParseError` (`Engine/ScriptAnalyzer.cs`, 1.25.0), so with
/// `-Severity Warning,Error` alone a script that does not parse passed.
/// The parser is checked separately rather than adding `ParseError` to the
/// list, so the check does not depend on the analyser's version or a
/// settings file that overrides the severities. With `analyzer` false only
/// the parse check runs (the tests, where the module may be missing).
fn script_lint_command(files: &[String], analyzer: bool) -> String {
    // Every rule at warning and above, but one: these scripts are run by a
    // person at a console (install, network setup, the ANGLE fetch), and
    // what they print is meant for that person, which is what Write-Host
    // is for.
    let rules = if analyzer {
        "Invoke-ScriptAnalyzer -Path $f -Severity Warning,Error -ExcludeRule PSAvoidUsingWriteHost"
    } else {
        ""
    };
    format!(
        "$found = @(foreach ($f in @({files})) {{ \
           $tokens = $errors = $null; \
           $full = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($f); \
           [void][System.Management.Automation.Language.Parser]::ParseFile($full, [ref]$tokens, [ref]$errors); \
           foreach ($e in $errors) {{ [pscustomobject]@{{ ScriptName = $f; Line = $e.Extent.StartLineNumber; RuleName = 'ParseError'; Message = $e.Message }} }}; \
           {rules} \
         }}); \
         $found | Format-Table -AutoSize ScriptName, Line, RuleName, Message | Out-String -Width 220; \
         if ($found.Count -gt 0) {{ exit 1 }}",
        files = files.join(", ")
    )
}

/// The workflows and the scripts, each with the linter for its language
/// (D541): actionlint, which also runs shellcheck over every `run:` block,
/// and shellcheck over the tracked `.sh` files, on Linux; PSScriptAnalyzer
/// over the tracked `.ps1` files on Windows, where PowerShell 5.1 is what
/// runs them.
fn lint_lane(steps: &mut Vec<Step>, machine: &Machine) {
    const LANE: Lane = Lane::Lint;
    let (shell, powershell) = match &machine.scripts {
        Ok(scripts) => scripts,
        Err(why) => {
            // Linting an empty list passes, which would say the scripts
            // are clean when nothing looked at them.
            let applies = matches!(machine.host, Host::Linux | Host::Windows);
            if applies {
                steps.push(Step::new(
                    LANE,
                    "scripts",
                    Action::Fail(format!("cannot list the scripts to lint: {why}")),
                ));
                return;
            }
            &(Vec::new(), Vec::new())
        }
    };
    match machine.host {
        Host::Linux => {
            steps.push(Step::new(
                LANE,
                "actionlint",
                if machine.actionlint {
                    Action::Run {
                        program: "actionlint".to_owned(),
                        args: Vec::new(),
                        env: Vec::new(),
                    }
                } else {
                    Action::Missing {
                        why: "actionlint is not installed".to_owned(),
                        fix: "go install github.com/rhysd/actionlint/cmd/actionlint@v1.7.12"
                            .to_owned(),
                    }
                },
            ));
            steps.push(Step::new(
                LANE,
                "shellcheck",
                if machine.shellcheck {
                    Action::Run {
                        program: "shellcheck".to_owned(),
                        args: shell.clone(),
                        env: Vec::new(),
                    }
                } else {
                    Action::Missing {
                        why: "shellcheck is not installed".to_owned(),
                        fix: "sudo apt-get install -y shellcheck".to_owned(),
                    }
                },
            ));
        }
        Host::Windows => {
            let files: Vec<String> = powershell
                .iter()
                .map(|f| crate::package::ps_quote(f))
                .collect();
            let script = script_lint_command(&files, true);
            steps.push(Step::new(
                LANE,
                "psscriptanalyzer",
                if machine.script_analyzer {
                    Action::Run {
                        program: "powershell".to_owned(),
                        args: vec![
                            "-NoProfile".to_owned(),
                            "-NonInteractive".to_owned(),
                            "-Command".to_owned(),
                            script,
                        ],
                        env: Vec::new(),
                    }
                } else {
                    Action::Missing {
                        why: "PSScriptAnalyzer is not installed".to_owned(),
                        fix: "Install-Module PSScriptAnalyzer -RequiredVersion 1.25.0 -Scope CurrentUser".to_owned(),
                    }
                },
            ));
        }
        Host::MacOs | Host::Other => steps.push(Step::new(
            LANE,
            "lint",
            Action::NotHere(
                "CI's Linux and Windows jobs lint the workflows and scripts".to_owned(),
            ),
        )),
    }
}

/// The website (D552): what CI's `site` job runs, from the repository root.
///
/// `npm --prefix site` runs each of the site's own scripts in `site/`, so
/// the lane is the commands a person types there. The build's `prebuild`
/// syncs the assets and builds the engine (`scripts/build-engine.mjs`:
/// strobe-web for wasm32 in `release-web`, then `wasm-bindgen`), so a change
/// that breaks the browser build fails here; the smoke test then plays a
/// scene and an error in that engine in Chromium. Every host can run it:
/// nothing in it is Linux's or Windows's.
fn site_lane(steps: &mut Vec<Step>, machine: &Machine) {
    const LANE: Lane = Lane::Site;
    /// The variable `onnxruntime-node`'s install script reads to choose
    /// whether it downloads the CUDA execution provider (D569).
    const ONNXRUNTIME_CUDA: &str = "ONNXRUNTIME_NODE_INSTALL_CUDA";
    /// The variable `site/playwright.config.ts` reads to leave the `/play`
    /// specs out of a run, for the step that runs them on their own.
    const SKIP_PLAY: &str = "STROBE_E2E_SKIP_PLAY";
    let Some(npm) = &machine.npm else {
        steps.push(Step::new(
            LANE,
            "site",
            Action::Missing {
                why: "npm is not installed".to_owned(),
                fix: "install Node.js at the version in site/.nvmrc".to_owned(),
            },
        ));
        return;
    };
    let npm_with = |args: &[&str], env: Vec<(&'static str, String)>| Action::Run {
        program: npm.clone(),
        args: ["--prefix", "site"]
            .iter()
            .chain(args)
            .map(|arg| (*arg).to_owned())
            .collect(),
        env,
    };
    let npm_run = |args: &[&str]| npm_with(args, Vec::new());
    // `npm ci` installs exactly package-lock.json, and fails when it no
    // longer matches package.json, as `--locked` does for cargo.
    // `onnxruntime-node` (under `@huggingface/transformers`, for the CLIP
    // scripts) downloads its CUDA binaries from GitHub on Linux x64 unless
    // told not to, and that download is gone (404) for its pinned 1.21.0.
    // Nothing here runs ONNX on a GPU, so the install skips it (D569).
    let npm_ci = npm_with(&["ci"], vec![(ONNXRUNTIME_CUDA, "skip".to_owned())]);
    steps.push(Step::new(LANE, "npm ci", npm_ci).timeout(10));
    steps.push(Step::new(LANE, "lint", npm_run(&["run", "lint"])).timeout(10));
    steps.push(Step::new(LANE, "typecheck", npm_run(&["run", "typecheck"])).timeout(10));
    steps.push(Step::new(LANE, "unit", npm_run(&["test"])).timeout(10));
    let build = match engine_prerequisite(machine) {
        Some(missing) => missing,
        None => npm_run(&["run", "build"]),
    };
    // A cold wasm build of the renderer in `release-web` takes minutes.
    steps.push(Step::new(LANE, "build", build).timeout(30));
    // The Chromium build this Playwright pins: a download the first time,
    // nothing after. CI restores it from a cache keyed by that version.
    steps.push(Step::new(LANE, "chromium", npm_run(&["run", "browser"])).timeout(10));
    // The rest of the suite first (axe in both themes, the 390 px overflow
    // check, navigation, focus traps, the stubbed new release, no console
    // errors), in parallel; then /play alone on one worker (D863).
    let rest = npm_with(&["run", "test:e2e"], vec![(SKIP_PLAY, "1".to_owned())]);
    steps.push(Step::new(LANE, "e2e", rest).timeout(15));
    steps.push(Step::new(LANE, "play e2e", npm_run(&["run", "test:play"])).timeout(10));
}

/// Why the engine cannot be built here, or none: the wasm target and
/// `wasm-bindgen` at exactly the version Cargo.lock pins, which
/// `build-engine.mjs` checks too.
fn engine_prerequisite(machine: &Machine) -> Option<Action> {
    if !machine.wasm_target {
        return Some(Action::Missing {
            why: format!("the {WASM_TARGET} standard library is not installed"),
            fix: format!("rustup target add {WASM_TARGET}"),
        });
    }
    let Some(pinned) = &machine.pinned_bindgen else {
        return Some(Action::Missing {
            why: "Cargo.lock names no wasm-bindgen".to_owned(),
            fix: "cargo update -p wasm-bindgen".to_owned(),
        });
    };
    let fix = format!("cargo install wasm-bindgen-cli --version {pinned} --locked");
    match &machine.wasm_bindgen {
        Some(installed) if installed == pinned => None,
        Some(installed) => Some(Action::Missing {
            why: format!("wasm-bindgen {installed} is installed, but Cargo.lock pins {pinned}"),
            fix,
        }),
        None => Some(Action::Missing {
            why: "wasm-bindgen is not installed".to_owned(),
            fix,
        }),
    }
}

/// The version Cargo.lock records for the package `name` (its first entry).
fn locked_version(lock: &str, name: &str) -> Option<String> {
    let wanted = format!("name = \"{name}\"");
    let mut lines = lock.lines();
    lines.by_ref().find(|line| line.trim() == wanted)?;
    let version = lines.next()?.trim().strip_prefix("version = ")?;
    Some(version.trim_matches('"').to_owned())
}

/// `program`, ready for its arguments. Windows PowerShell gets no
/// `PSModulePath`: one handed on by PowerShell 7 names that version's modules
/// first, and Windows PowerShell then has no `Get-FileHash` (D498). Without it,
/// it uses its own.
fn program_command(program: &str) -> Command {
    let mut command = Command::new(program);
    if program == "powershell" {
        command.env_remove("PSModulePath");
    }
    command
}

/// `program args`'s standard output when it runs and succeeds.
fn tool_output(program: &str, args: &[&str]) -> Option<String> {
    program_command(program)
        .args(args)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Whether `program args` runs and succeeds, with its output discarded.
fn tool_works(program: &str, args: &[&str]) -> bool {
    program_command(program)
        .args(args)
        .output()
        .is_ok_and(|output| output.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_powershell_is_not_handed_another_versions_modules() {
        let cleared = |program: &str| {
            program_command(program)
                .get_envs()
                .any(|(key, value)| key == "PSModulePath" && value.is_none())
        };
        assert!(cleared("powershell"), "it finds its own modules");
        assert!(!cleared("cargo"), "nothing else is touched");
    }

    fn args(lanes: &[Lane]) -> Args {
        Args {
            lanes: lanes.to_vec(),
            strict: false,
            shipping: false,
            allow_gl_skip: false,
            no_deny: false,
            nextest: false,
            shard: None,
        }
    }

    fn machine(host: Host) -> Machine {
        Machine {
            host,
            cargo: "cargo".to_owned(),
            deny: true,
            windows_target: true,
            wasm_target: true,
            npm: Some("npm".to_owned()),
            wasm_bindgen: Some("0.2.129".to_owned()),
            pinned_bindgen: Some("0.2.129".to_owned()),
            nextest: true,
            xvfb: true,
            actionlint: true,
            shellcheck: true,
            script_analyzer: true,
            scripts: Ok((
                vec!["scripts/check-linux.sh".to_owned()],
                vec!["scripts/fetch-angle.ps1".to_owned()],
            )),
            ci: false,
            require_gl_set: false,
            lan_set: false,
            skip_log: PathBuf::from("target/test-skips.log"),
        }
    }

    fn names(steps: &[Step]) -> Vec<String> {
        steps
            .iter()
            .map(|s| format!("{} {}", s.lane.label(), s.name))
            .collect()
    }

    fn command(step: &Step) -> String {
        describe(&step.action)
    }

    #[test]
    fn all_is_every_ci_lane_in_order() {
        assert_eq!(
            expand(&[]),
            Lane::ALL.to_vec(),
            "no lane named means all of them"
        );
        assert_eq!(
            expand(&[Lane::Test, Lane::All]),
            vec![
                Lane::Test,
                Lane::Fmt,
                Lane::Lint,
                Lane::Check,
                Lane::Deny,
                Lane::Generated,
                Lane::Render,
                Lane::Build,
                Lane::Package,
                Lane::Site
            ],
            "a lane named twice runs once, where it was first named"
        );
        assert_eq!(
            expand(&[Lane::Doctor]),
            Lane::ALL.to_vec(),
            "doctor alone looks at every lane"
        );
    }

    #[test]
    fn a_run_without_tests_does_not_report_an_old_skip_log() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("xtask-skips-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let log = dir.join("test-skips.log");
        std::fs::write(&log, "render::a\tno headless context (EGL)\n")?;
        let render = plan(
            &[Lane::Render],
            &args(&[Lane::Render]),
            &machine(Host::Linux),
            None,
        );
        let test = plan(
            &[Lane::Test],
            &args(&[Lane::Test]),
            &machine(Host::Linux),
            None,
        );
        let (without, with) = (skips_for(&render, &log), skips_for(&test, &log));
        std::fs::remove_dir_all(&dir)?;
        assert!(
            without.is_none(),
            "an earlier run's skips are not this run's: {without:?}"
        );
        assert!(with.is_some(), "a run with the test lane reports its skips");
        Ok(())
    }

    #[test]
    fn every_dependency_resolving_cargo_command_is_locked() {
        for host in [Host::Linux, Host::Windows, Host::MacOs] {
            let mut every = args(&[Lane::All, Lane::Conventions]);
            every.shipping = true;
            let steps = plan(&expand(&every.lanes), &every, &machine(host), None);
            for step in &steps {
                let Action::Run { program, args, .. } = &step.action else {
                    continue;
                };
                // npm's scripts are not cargo's subcommands; its lockfile
                // is held by `npm ci`.
                if program.starts_with("npm") {
                    continue;
                }
                let resolving = args.iter().any(|a| {
                    ["build", "clippy", "test", "run", "doc", "deny"].contains(&a.as_str())
                });
                assert!(
                    !resolving || args.iter().any(|a| a == "--locked"),
                    "{host:?} {}: {}",
                    step.name,
                    command(step)
                );
            }
        }
    }

    #[test]
    fn each_host_gets_its_ci_jobs_policy() {
        let all = expand(&[]);
        let linux = plan(&all, &args(&[]), &machine(Host::Linux), None);
        let windows = plan(&all, &args(&[]), &machine(Host::Windows), None);
        let macos = plan(&all, &args(&[]), &machine(Host::MacOs), None);
        let runs = |steps: &[Step], name: &str| {
            steps
                .iter()
                .any(|s| s.name == name && matches!(s.action, Action::Run { .. }))
        };
        assert!(runs(&linux, "clippy no-midi"), "Linux checks without MIDI");
        assert!(runs(&linux, "windows clippy"), "Linux cross-checks Windows");
        assert!(runs(&linux, "app smoke"), "Linux renders");
        assert!(!runs(&linux, "release-fast"), "Linux builds no release");
        assert!(
            runs(&windows, "release-fast"),
            "Windows builds release-fast"
        );
        assert!(!runs(&windows, "windows clippy"), "Windows checks natively");
        assert!(!runs(&windows, "app smoke"), "Windows has no Xvfb lane");
        let mac_clippy = macos.iter().find(|s| s.name == "clippy");
        assert!(
            mac_clippy.is_some_and(|s| command(s).contains("--exclude strobe-gfx")),
            "macOS checks the portable crates: {:?}",
            mac_clippy.map(command)
        );
        assert!(
            macos
                .iter()
                .any(|s| s.name == "clippy whole" && s.informational),
            "macOS's whole-workspace clippy is informational"
        );
    }

    #[test]
    fn a_missing_tool_is_missing_and_strict_makes_it_fail() {
        let mut bare = machine(Host::Linux);
        bare.deny = false;
        bare.xvfb = false;
        bare.windows_target = false;
        let steps = plan(&expand(&[]), &args(&[]), &bare, None);
        let missing: Vec<&str> = steps
            .iter()
            .filter(|s| matches!(s.action, Action::Missing { .. }))
            .map(|s| s.name)
            .collect();
        assert_eq!(
            missing,
            vec![
                "windows clippy",
                "windows shadertoy",
                "cargo-deny",
                "app smoke",
                "auto-controls window"
            ],
            "every step whose tool is absent is missing, not skipped"
        );
        let deny = Action::Missing {
            why: "cargo-deny is not installed".to_owned(),
            fix: "cargo install cargo-deny --locked".to_owned(),
        };
        assert!(
            matches!(execute(&deny, None, false), Outcome::Missing(_)),
            "without --strict a missing step is reported"
        );
        assert!(
            matches!(execute(&deny, None, true), Outcome::Failed(_)),
            "with --strict it fails"
        );
        let not_here = Action::NotHere("Linux only".to_owned());
        assert!(
            matches!(execute(&not_here, None, true), Outcome::NotHere(_)),
            "a lane that does not apply is never a failure"
        );
    }

    /// When git cannot list the scripts, the lint lane fails instead of
    /// linting an empty list and passing (R-09).
    #[test]
    fn a_script_list_git_could_not_make_fails_the_lint_lane() -> Result<()> {
        for host in [Host::Linux, Host::Windows] {
            let mut broken = machine(host);
            broken.scripts = Err("fatal: not a git repository".to_owned());
            let steps = plan(&[Lane::Lint], &args(&[Lane::Lint]), &broken, None);
            let [step] = steps.as_slice() else {
                bail!("{host:?}: one step expected, got {:?}", names(&steps));
            };
            assert!(
                matches!(&step.action, Action::Fail(why) if why.contains("not a git repository")),
                "{host:?}: the step fails with git's reason: {:?}",
                step.action
            );
            assert!(
                matches!(execute(&step.action, None, false), Outcome::Failed(_)),
                "{host:?}: it fails even without --strict"
            );
        }
        let elsewhere = machine(Host::MacOs);
        let mut broken = elsewhere.clone();
        broken.scripts = Err("no git".to_owned());
        let steps = plan(&[Lane::Lint], &args(&[Lane::Lint]), &broken, None);
        assert!(
            steps.iter().all(|s| matches!(s.action, Action::NotHere(_))),
            "a host the lane does not apply to is not failed by it"
        );
        Ok(())
    }

    #[test]
    fn listing_the_scripts_outside_a_repository_is_an_error() -> Result<()> {
        let outside = crate::package::Scratch::new("not-a-repo")?;
        // The temp folder can itself be inside a repository (a checkout
        // under /tmp, a home folder under git): stop git's search for one
        // at the folder's parent, so it sees no repository at all.
        let ceiling = outside.path().parent().unwrap_or(outside.path());
        let listed = tracked_with(
            outside.path(),
            "*.sh",
            &[("GIT_CEILING_DIRECTORIES", ceiling)],
        );
        assert!(
            listed.is_err(),
            "an empty list is not an answer: {listed:?}"
        );
        let root = crate::workspace_root()?;
        let scripts = tracked(&root, "*.sh")?;
        assert!(
            scripts.iter().any(|path| path.ends_with(".sh")),
            "the checkout's shell scripts are listed: {scripts:?}"
        );
        Ok(())
    }

    #[test]
    fn strict_ends_with_the_tree_check_and_shipping_adds_release() {
        let mut ship = args(&[Lane::Build]);
        ship.shipping = true;
        let steps = plan(
            &expand(&ship.lanes),
            &ship,
            &machine(Host::Windows),
            Some(String::new()),
        );
        assert_eq!(
            names(&steps),
            vec!["build release-fast", "build release", "all clean tree"],
            "the shipping build follows release-fast, and strict checks the tree last"
        );
        assert!(
            matches!(
                execute(&Action::CleanTree("not this".to_owned()), None, true),
                Outcome::Failed(_)
            ),
            "a tree that differs fails"
        );
    }

    #[test]
    fn rewriting_an_already_dirty_file_changes_the_tree_state() {
        let porcelain = " M docs/a.md\n?? new.txt\n";
        let files = |a: &'static [u8]| {
            move |path: &str| match path {
                "docs/a.md" => Some(a.to_vec()),
                "new.txt" => Some(b"same".to_vec()),
                _ => None,
            }
        };
        let before = tree_state(porcelain, files(b"first"));
        assert_eq!(
            before,
            tree_state(porcelain, files(b"first")),
            "the same files give the same state"
        );
        assert_ne!(
            before,
            tree_state(porcelain, files(b"second")),
            "the status text is unchanged but the content is not"
        );
    }

    #[test]
    fn ci_runners_bind_every_interface_and_linux_requires_gl() -> anyhow::Result<()> {
        let mut runner = machine(Host::Windows);
        runner.ci = true;
        let first = |steps: Vec<Step>| steps.into_iter().next();
        let (Some(windows), Some(linux), Some(desk)) = (
            first(test_steps(&args(&[]), &runner)),
            first(test_steps(&args(&[]), &machine(Host::Linux))),
            first(test_steps(&args(&[]), &machine(Host::Windows))),
        ) else {
            return Err(anyhow::anyhow!("a test lane with no step"));
        };
        assert!(
            command(&windows).contains("STROBE_TEST_LAN=1"),
            "{}",
            command(&windows)
        );
        assert!(
            !command(&desk).contains("STROBE_TEST_LAN"),
            "a desk does not (D503)"
        );
        assert!(
            command(&linux).contains("STROBE_REQUIRE_HEADLESS_GL=1"),
            "{}",
            command(&linux)
        );
        Ok(())
    }

    #[test]
    fn nextest_runs_the_tests_and_cargo_runs_the_doctests() {
        let mut with = args(&[Lane::Test]);
        with.nextest = true;
        let mut runner = machine(Host::Windows);
        runner.ci = true;
        let steps = test_steps(&with, &runner);
        let commands: Vec<String> = steps.iter().map(command).collect();
        assert_eq!(
            names(&steps),
            vec!["test nextest", "test doctests"],
            "two steps: {commands:?}"
        );
        assert!(
            commands.first().is_some_and(
                |c| c.contains("cargo nextest run --locked") && c.contains("--profile ci")
            ),
            "nextest with the CI profile on a runner: {commands:?}"
        );
        assert!(
            commands
                .get(1)
                .is_some_and(|c| c.ends_with("--all-features --doc")),
            "doctests through cargo: {commands:?}"
        );
        runner.nextest = false;
        assert!(
            matches!(
                test_steps(&with, &runner).first().map(|s| &s.action),
                Some(Action::Missing { .. })
            ),
            "asked for and absent is missing"
        );
    }

    #[test]
    fn the_shards_are_nextest_slices_and_only_the_first_runs_the_doctests() {
        let mut part = args(&[Lane::Test]);
        part.nextest = true;
        for (text, partition, doctests) in [
            ("1/2", "--partition slice:1/2", true),
            ("2/2", "--partition slice:2/2", false),
        ] {
            part.shard = text.parse().ok();
            let steps = test_steps(&part, &machine(Host::Linux));
            assert_eq!(
                names(&steps),
                vec!["test nextest", "test doctests"],
                "{text}: the same two steps"
            );
            assert!(
                steps.first().is_some_and(|s| {
                    let command = command(s);
                    command.contains("--workspace --all-features") && command.ends_with(partition)
                }),
                "{text}: every test of the workspace is dealt out: {steps:?}"
            );
            assert_eq!(
                steps
                    .get(1)
                    .is_some_and(|s| matches!(s.action, Action::Run { .. })),
                doctests,
                "{text}: the doctests run once: {steps:?}"
            );
        }
        for wrong in ["", "1", "0/2", "3/2", "1/0", "a/b", "1/2/3", "-1/2"] {
            assert!(
                wrong.parse::<Shard>().is_err(),
                "`{wrong}` names no part, and must not run as if it did"
            );
        }
    }

    #[test]
    fn the_wasm_clippy_names_the_browser_crates_without_native() {
        let steps = plan(&[Lane::Check], &args(&[]), &machine(Host::Linux), None);
        let wasm = steps.iter().find(|s| s.name == "clippy wasm").map(command);
        assert!(
            wasm.as_deref()
                .is_some_and(|c| c.contains("-p strobe-web -p strobe-gfx")
                    && c.contains("--no-default-features")
                    && c.contains("--target wasm32-unknown-unknown")),
            "strobe-web and strobe-gfx for wasm32, without native: {wasm:?}"
        );
    }

    #[test]
    fn the_site_lane_builds_the_engine_and_plays_it_on_every_host() {
        for host in [Host::Linux, Host::Windows, Host::MacOs] {
            let steps = plan(&[Lane::Site], &args(&[]), &machine(host), None);
            assert_eq!(
                names(&steps),
                vec![
                    "site npm ci",
                    "site lint",
                    "site typecheck",
                    "site unit",
                    "site build",
                    "site chromium",
                    "site e2e",
                    "site play e2e"
                ],
                "{host:?}"
            );
            assert!(
                steps.iter().all(|s| matches!(s.action, Action::Run { .. })),
                "{host:?} runs every step: {:?}",
                steps.iter().map(command).collect::<Vec<_>>()
            );
            assert!(
                steps
                    .iter()
                    .all(|s| command(s).contains("npm --prefix site ")),
                "{host:?} runs the site's own scripts from the root"
            );
            let install = steps.iter().find(|s| s.name == "npm ci").map(command);
            assert_eq!(
                install.as_deref(),
                Some("ONNXRUNTIME_NODE_INSTALL_CUDA=skip npm --prefix site ci"),
                "{host:?}: npm ci skips onnxruntime-node's CUDA download (D569)"
            );
        }
    }

    #[test]
    fn the_engine_needs_the_wasm_target_and_the_locked_wasm_bindgen() {
        let build = |machine: &Machine| {
            plan(&[Lane::Site], &args(&[]), machine, None)
                .into_iter()
                .find(|s| s.name == "build")
                .map(|s| s.action)
        };
        let mut stale = machine(Host::Linux);
        stale.wasm_bindgen = Some("0.2.100".to_owned());
        assert!(
            matches!(build(&stale), Some(Action::Missing { why, .. }) if why.contains("0.2.129")),
            "a wasm-bindgen that does not match Cargo.lock is missing"
        );
        let mut bare = machine(Host::Linux);
        bare.wasm_target = false;
        assert!(
            matches!(build(&bare), Some(Action::Missing { .. })),
            "no wasm target, no engine"
        );
        let mut no_node = machine(Host::Linux);
        no_node.npm = None;
        let steps = plan(&[Lane::Site], &args(&[]), &no_node, None);
        assert!(
            steps.len() == 1
                && matches!(
                    steps.first().map(|s| &s.action),
                    Some(Action::Missing { .. })
                ),
            "without npm the lane is one missing step"
        );
        assert_eq!(
            locked_version(
                "[[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.129\"\n",
                "wasm-bindgen"
            )
            .as_deref(),
            Some("0.2.129"),
            "the version is read from Cargo.lock's entry"
        );
    }

    #[test]
    fn the_powershell_lint_fails_a_script_that_does_not_parse() -> Result<()> {
        // PSScriptAnalyzer drops parse errors under `-Severity Warning,Error`,
        // so the lane must parse each script itself.
        let windows = plan(&[Lane::Lint], &args(&[]), &machine(Host::Windows), None);
        let lint = windows
            .iter()
            .find(|s| s.name == "psscriptanalyzer")
            .map(command)
            .unwrap_or_default();
        assert!(
            lint.contains("Language.Parser]::ParseFile") && lint.contains("Invoke-ScriptAnalyzer"),
            "the Windows lint parses each script and runs the analyser: {lint}"
        );

        // Run the parse check where there is a PowerShell: CI's Windows job,
        // or a machine with `pwsh`.
        let dir = std::env::temp_dir().join(format!("xtask-pslint-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let broken = dir.join("broken.ps1");
        let fine = dir.join("fine.ps1");
        std::fs::write(&broken, "function Broken {\n    if ($true) {\n")?;
        std::fs::write(&fine, "function Fine {\n    'ok'\n}\n")?;
        let run = |file: &std::path::Path| {
            let script =
                script_lint_command(&[crate::package::ps_quote(&file.to_string_lossy())], false);
            ["powershell", "pwsh"].into_iter().find_map(|shell| {
                Command::new(shell)
                    .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                    .output()
                    .ok()
            })
        };
        let outcome = run(&broken).zip(run(&fine));
        std::fs::remove_dir_all(&dir)?;
        let Some((broken, fine)) = outcome else {
            // No PowerShell here; the plan check above still ran.
            return Ok(());
        };
        let report = String::from_utf8_lossy(&broken.stdout);
        assert!(
            !broken.status.success() && report.contains("ParseError"),
            "a script that does not parse fails the lint: {report}"
        );
        assert!(
            fine.status.success(),
            "a script that parses passes the parse check: {}",
            String::from_utf8_lossy(&fine.stdout)
        );
        Ok(())
    }

    #[test]
    fn a_timeout_stops_a_step_that_hangs() {
        let (program, args): (&str, &[&str]) = if cfg!(windows) {
            ("powershell", &["-NoProfile", "-Command", "Start-Sleep 30"])
        } else {
            ("sleep", &["30"])
        };
        let Ok(child) = Command::new(program).args(args).spawn() else {
            // No such shell here; nothing to measure.
            return;
        };
        let started = Instant::now();
        let outcome = wait(child, Some(Duration::from_millis(300)), program);
        assert!(
            matches!(&outcome, Outcome::Failed(why) if why.contains("timeout")),
            "{outcome:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "it did not wait for the sleep"
        );
    }
}

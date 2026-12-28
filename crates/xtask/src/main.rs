// ============================================================================
// Module:       xtask (binary crate root)
// Description:  The workspace's own tooling behind `cargo xtask`: the local
//               CI runner, the changelog, credits and decisions generators,
//               the release-notes drafter, the nightly notes, the bench and
//               corpus shortcuts, the release zip and its checks, crash-dump
//               symbolication, and the icon renderer.
//
// Dependencies: clap, anyhow; modules brand, changelog, ci, credits, bench,
//               corpus, decisions, native, nightly_notes, package, perfrun,
//               process, rc, release_notes, symbolicate
// ============================================================================

//! `cargo xtask`: the repository's tooling, written in the repository's
//! language.
//!
//! ```text
//! cargo xtask ci                              # everything CI runs, in CI's order
//! cargo xtask changelog                       # regenerate CHANGELOG.md
//! cargo xtask changelog --check               # what CI runs
//! cargo xtask changelog --release v0.2.0      # write the section before tagging
//! cargo xtask release-notes v0.7.0            # draft docs/release-notes/v0.7.0.md from the template
//! cargo xtask release-notes --check           # what CI runs: no prose section left as a placeholder
//! cargo xtask nightly-notes --from <rev>       # what changed since a build, with its pull requests and commits
//! cargo xtask bench -- --size 1280x720        # strobe-bench, in release
//! cargo xtask corpus -- --library scenes     # compatibility report over a scene folder
//! cargo xtask perfrun                         # a minute of a fixed playlist in the app, perf: lines judged
//! cargo xtask symbolicate crash-….dmp         # a crash dump as a readable stack
//! cargo xtask brand [--check]                 # icon PNGs and .ico from the SVG sources
//! cargo xtask credits [--check]               # THIRD_PARTY.md from git and Cargo.lock
//! cargo xtask credits --notices <file>        # the release zip's full licence texts
//! cargo xtask sbom-native --sbom <f> --dir <d> # the release DLLs into its SBOM
//! ```
//!
//! The `xtask` alias in `.cargo/config.toml` is the whole installation.
//!
//! Why a crate and not `cargo run --example` or a shell script: an example
//! belongs to one package, so tooling for the *workspace* ends up parked in
//! whichever crate happened to be convenient, and every example is compiled
//! into that crate's `--all-targets` builds for no reason but to keep it
//! from rotting. A crate of its own is built and linted by the same
//! `--workspace` commands as everything else, so it cannot rot either, it
//! can have unit tests (the changelog parser does), and it works the same
//! on Windows as on Linux, which a bash script would not. It is a binary
//! with no library API, so nothing links against it.
//!
//! Every command is run from the workspace root regardless of where it is
//! invoked: the root comes from this crate's manifest directory (cargo's
//! `CARGO_MANIFEST_DIR` at run time, the compile-time one as the fallback;
//! see `workspace_root`), and the process changes into it before doing
//! anything. That is what lets `cargo xtask ci` work from inside
//! `crates/strobe-gfx`.

mod bench;
mod brand;
mod changelog;
mod ci;
mod corpus;
mod credits;
mod decisions;
mod native;
mod nightly_notes;
mod package;
mod perfrun;
mod process;
mod rc;
mod release_notes;
mod symbolicate;

use anyhow::{Context as _, Result, anyhow};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;

/// The command line.
#[derive(Parser, Debug)]
#[command(
    name = "cargo xtask",
    about = "Strobe's workspace tooling",
    arg_required_else_help = true
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// One subcommand per job.
#[derive(Subcommand, Debug)]
enum Command {
    /// Run locally what CI runs, as lanes: fmt, lint, check (clippy, the
    /// no-default-feature and wasm builds, rustdoc, the Windows
    /// cross-check), test, deny, generated (changelog, icon, credits,
    /// decisions), render, build, package and site, each where this host's
    /// CI job runs it. Stops at the first failure and says which step it was.
    Ci(ci::Args),
    /// Regenerate CHANGELOG.md from the git history.
    Changelog {
        /// Compare the committed file's released sections against the
        /// history without rewriting anything. The `Unreleased` section is
        /// exempt.
        #[arg(long, conflicts_with = "release")]
        check: bool,
        /// Write the section for a release that is about to be tagged, so
        /// the tag lands on a tree whose changelog is already final.
        #[arg(long, value_name = "vX.Y.Z")]
        release: Option<String>,
    },
    /// Draft a release's notes from `.github/release-notes-template.md`
    /// into `docs/release-notes/vX.Y.Z.md`, filling what git knows, or with
    /// `--check` fail while a prose section is still a placeholder (D997).
    ReleaseNotes(release_notes::Args),
    /// Write a nightly build's notes from the git history: what changed
    /// since the nightly before it and since the last release, each change
    /// with its pull request and commit (D1370).
    NightlyNotes(nightly_notes::Args),
    /// Run strobe-bench in release mode. Arguments after `--` go to it
    /// unchanged, e.g. `cargo xtask bench -- --size 1280x720 --api gles`.
    Bench {
        /// Arguments forwarded to strobe-bench.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Measure a folder of scenes: load each the way the app does (script
    /// included), compile and render it in both GLSL dialects, and write
    /// `target/corpus/report.{json,md}` (D195). Arguments after `--` go to
    /// strobe-corpus, e.g. `cargo xtask corpus -- --library scenes`.
    Corpus {
        /// The cargo profile to build strobe-corpus in: `release` (the
        /// default, for timings worth comparing), `release-fast` or `dev`
        /// for correctness runs that only need the statuses and frames.
        #[arg(long, default_value = "release")]
        profile: String,
        /// Arguments forwarded to strobe-corpus.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Play a fixed playlist in the real app for a minute or more with its
    /// diagnostics in a scratch folder, read the `perf:` lines from its log
    /// and exit non-zero when the share of missed refreshes passes a limit
    /// (G-16, D933).
    Perfrun(perfrun::Args),
    /// Turn a crash minidump into a readable stack with the build's own
    /// debug information. Needs `cargo install dump_syms minidump-stackwalk
    /// --locked`.
    Symbolicate(symbolicate::Args),
    /// Render the application icon PNGs and `icon.ico` from the SVG
    /// sources in `assets/brand`.
    Brand {
        /// Fail if a committed file differs from a fresh render instead of
        /// writing anything.
        #[arg(long)]
        check: bool,
    },
    /// Stage the release zip and its symbols zip from a build (Windows,
    /// D537): the program, the pinned native DLLs, the scene library and
    /// the licences.
    Package(package::PackageArgs),
    /// Unpack a release zip outside the checkout and check it is what a
    /// user should get: the file list, the DLLs, the notices, the version
    /// resource, the symbols, and that `strobe --diagnose` runs (D537).
    PackageCheck(package::CheckArgs),
    /// The release-candidate harness for a real Windows machine (D537):
    /// the package checks, each GL backend drawing, an injected crash
    /// symbolicated against the archived PDB, and `evidence.json`.
    Rc(rc::Args),
    /// Write docs/DECISIONS_BY_AREA.md: every decision under each crate it
    /// names (D539).
    Decisions {
        /// Fail if the committed index differs from a fresh one instead of
        /// writing it.
        #[arg(long)]
        check: bool,
    },
    /// Add the native files the release carries (ANGLE, the D3D compiler,
    /// the Vulkan loader) to a CycloneDX SBOM, each checked against
    /// scripts/native-deps.json (D536).
    SbomNative(native::Args),
    /// Write THIRD_PARTY.md: the contributors from the git history and
    /// every crate in strobe.exe with its licence, for the About page.
    Credits {
        /// Fail if the committed file differs from a fresh one instead of
        /// writing it.
        #[arg(long, conflicts_with = "notices")]
        check: bool,
        /// Write the release zip's third-party notices (every shipped
        /// crate's version and full licence texts) to this file instead.
        #[arg(long, value_name = "FILE")]
        notices: Option<PathBuf>,
    },
}

/// The workspace root: `crates/xtask/../..`.
///
/// `cargo run` names the manifest directory at run time, and that one wins
/// over the one compiled in: two checkouts sharing a target directory (a
/// worktree built with `CARGO_TARGET_DIR`) share one `xtask` binary, which
/// cargo does not rebuild when the sources match, so the compiled-in path
/// can name the other checkout and `ci` would check the wrong tree.
fn workspace_root() -> Result<PathBuf> {
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR")
        .map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")), PathBuf::from);
    manifest
        .parent()
        .and_then(std::path::Path::parent)
        .map(std::path::Path::to_path_buf)
        .ok_or_else(|| anyhow!("{} has no workspace root above it", manifest.display()))
}

/// Parses the command line and runs one subcommand from the workspace root.
fn run() -> Result<()> {
    let cli = Cli::parse();
    let root = workspace_root()?;
    // Paths a person typed are relative to where they typed them.
    let invoked_from = std::env::current_dir().context("could not read the current directory")?;
    std::env::set_current_dir(&root).with_context(|| {
        format!(
            "could not change into the workspace root {}",
            root.display()
        )
    })?;
    match cli.command {
        Command::Ci(args) => ci::run(&args),
        Command::Changelog { check, release } => changelog::run(check, release.as_deref()),
        Command::ReleaseNotes(args) => release_notes::run(&args),
        Command::NightlyNotes(args) => nightly_notes::run(&args.anchored(&invoked_from)),
        Command::Bench { args } => bench::run(&args),
        Command::Corpus { profile, args } => corpus::run(&profile, &args),
        Command::Perfrun(args) => perfrun::run(&args),
        Command::Symbolicate(args) => symbolicate::run(&args.anchored(&invoked_from)),
        Command::Brand { check } => brand::run(check),
        Command::Decisions { check } => decisions::run(check),
        Command::SbomNative(args) => native::run(&args.anchored(&invoked_from)),
        Command::Package(args) => package::run_package(&args.anchored(&invoked_from)),
        Command::PackageCheck(args) => package::run_check(&args.anchored(&invoked_from)),
        Command::Rc(args) => rc::run(&args.anchored(&invoked_from)),
        Command::Credits { check, notices } => {
            let notices = notices.map(|path| invoked_from.join(path));
            credits::run(check, notices.as_deref())
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // `{:#}` prints the whole context chain on one line, which is
            // what turns "failed to run git" into "failed to run git: No
            // such file or directory".
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

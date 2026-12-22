// ============================================================================
// Module:       workflow_scripts (integration test)
// Description:  The shell scripts the workflows decide with, run: which jobs
//               a pull request may skip, and the hashes in a release's notes.
//
// Dependencies: anyhow, serde_json; strobe_conventions::sources; bash, jq,
//               scripts/
// ============================================================================

//! `ci-ok` passes when a job was skipped because `scripts/ci-changes.sh`
//! said it could be, so a path missing there is a red master behind a green
//! pull request (D1148). `scripts/release-checksums.sh` writes the hashes a
//! user compares a download with. `scripts/ci-rerun.sh` runs again only what
//! GitHub gave no runner (D1162). All are run here by the bash CI has.

use anyhow::{Context as _, Result, bail, ensure};
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use strobe_conventions::sources::workspace_root;

/// The bash to run the scripts with. On Windows it is Git's: a bare `bash`
/// there is WSL's, or nothing.
fn bash() -> &'static str {
    if cfg!(windows) {
        "C:/Program Files/Git/bin/bash.exe"
    } else {
        "bash"
    }
}

/// Runs `script` with `args`, `input` on its standard input. `None` when
/// this machine has no bash, which only a developer's may be.
fn run(script: &str, args: &[&Path], input: &str) -> Result<Option<String>> {
    if cfg!(windows) && !Path::new(bash()).exists() {
        ensure!(std::env::var_os("CI").is_none(), "CI has no {}", bash());
        eprintln!("skipped: no {}", bash());
        return Ok(None);
    }
    let mut child = Command::new(bash())
        .arg(format!("scripts/{script}"))
        .args(args)
        .current_dir(workspace_root()?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("bash did not start")?;
    child
        .stdin
        .take()
        .context("no standard input")?
        .write_all(input.as_bytes())?;
    let output = child.wait_with_output()?;
    ensure!(output.status.success(), "{script}: {}", output.status);
    Ok(Some(String::from_utf8(output.stdout)?))
}

/// The verdicts for a pull request that changed `paths`: code, site,
/// package and macos.
fn verdicts(paths: &[&str]) -> Result<Option<[bool; 4]>> {
    let Some(said) = run("ci-changes.sh", &[], &format!("{}\n", paths.join("\n")))? else {
        return Ok(None);
    };
    let mut answers = [false; 4];
    let lines: Vec<&str> = said.lines().collect();
    ensure!(lines.len() == 4, "four verdicts, not {said:?}");
    for ((answer, line), name) in answers
        .iter_mut()
        .zip(lines)
        .zip(["code", "site", "package", "macos"])
    {
        *answer = match line.strip_prefix(name) {
            Some("=true") => true,
            Some("=false") => false,
            Some(_) | None => bail!("not a {name} verdict: {line:?}"),
        };
    }
    Ok(Some(answers))
}

#[test]
fn a_pull_request_skips_only_what_it_cannot_break() -> Result<()> {
    for (paths, expected) in [
        (
            &["docs/ROADMAP.md", "README.md"][..],
            [false, false, true, false],
        ),
        (
            &["docs/decisions/D1.md", "docs/hardware/run.ps1"],
            [false; 4],
        ),
        (
            &["docs/ROADMAP.md", "crates/strobe-io/src/hub.rs"],
            [true, false, false, true],
        ),
        (
            &["crates/strobe-gfx/src/caps.rs"],
            [true, true, false, true],
        ),
        (
            &["crates/strobe-app/src/app.rs"],
            [true, false, false, false],
        ),
        (
            &["site/src/app/roadmap/content.md"],
            [false, true, false, false],
        ),
        (&["Cargo.lock"], [true; 4]),
        // Markdown that is compiled in.
        (&["THIRD_PARTY.md"], [true, false, true, false]),
        (
            &[".github/release-notes-template.md"],
            [true, false, false, true],
        ),
        // Documents and pictures the site's build fails without.
        (&["docs/BENCHMARKS.md"], [false, true, false, false]),
        (
            &["docs/images/perform/editor.png"],
            [false, true, false, false],
        ),
        (&["assets/brand/icon-small.svg"], [true; 4]),
    ] {
        let Some(said) = verdicts(paths)? else {
            return Ok(());
        };
        assert_eq!(
            said, expected,
            "code, site, package and macos for {paths:?}"
        );
    }
    Ok(())
}

/// Every document `site/src/lib/repo-docs.ts` gives a page is one whose
/// change runs the site job, but the roadmap (D1148).
#[test]
fn a_document_with_a_page_on_the_site_runs_the_site_job() -> Result<()> {
    let source = fs::read_to_string(workspace_root()?.join("site/src/lib/repo-docs.ts"))?;
    let routes: Vec<&str> = source
        .lines()
        .filter_map(|line| line.trim().strip_prefix("\"docs/")?.split_once("\": \"/"))
        .map(|(name, _)| name)
        .collect();
    assert!(routes.len() >= 4, "the routes were not found: {routes:?}");
    for name in routes {
        let path = format!("docs/{name}");
        let Some([_, site, _, _]) = verdicts(&[&path])? else {
            return Ok(());
        };
        assert_eq!(site, name != "ROADMAP.md", "{path} is rendered by the site");
    }
    Ok(())
}

/// Every crate the macOS job builds or tests runs it, and only the ones
/// `xtask ci` leaves out there do not (D1162). `strobe-gfx` and
/// `strobe-shadertoy` are left out of its workspace steps but compiled by a
/// step of their own.
#[test]
fn a_crate_the_macos_job_covers_runs_it() -> Result<()> {
    let root = workspace_root()?;
    let source = fs::read_to_string(root.join("crates/xtask/src/ci.rs"))?;
    let listed = source
        .split_once("const NOT_ON_MACOS")
        .and_then(|(_, rest)| rest.split_once("];"))
        .map(|(list, _)| list)
        .context("no NOT_ON_MACOS in ci.rs")?;
    for entry in fs::read_dir(root.join("crates"))? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        let left_out = listed.contains(&format!("\"{name}\""));
        let compiled_anyway = ["strobe-gfx", "strobe-shadertoy"].contains(&name.as_str());
        let path = format!("crates/{name}/src/lib.rs");
        let Some([_, _, _, macos]) = verdicts(&[&path])? else {
            return Ok(());
        };
        assert_eq!(macos, !left_out || compiled_anyway, "{path}");
    }
    Ok(())
}

/// Whether `ci-rerun.sh --decide` would run the jobs again: (name,
/// conclusion, steps run) each. `None` without bash or jq, which CI has.
fn would_rerun(jobs: &[(&str, &str, usize)]) -> Result<Option<bool>> {
    let has_jq = Command::new("jq")
        .arg("--version")
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !has_jq {
        ensure!(std::env::var_os("CI").is_none(), "CI has no jq");
        eprintln!("skipped: no jq");
        return Ok(None);
    }
    let jobs: Vec<serde_json::Value> = jobs
        .iter()
        .map(|(name, conclusion, steps)| {
            serde_json::json!({
                "name": name,
                "conclusion": conclusion,
                "steps": vec![serde_json::json!({ "name": "step" }); *steps],
            })
        })
        .collect();
    let mut child = Command::new(bash())
        .args(["scripts/ci-rerun.sh", "--decide"])
        .current_dir(workspace_root()?)
        .stdin(Stdio::piped())
        .spawn()
        .context("bash did not start")?;
    child
        .stdin
        .take()
        .context("no standard input")?
        .write_all(serde_json::json!({ "jobs": jobs }).to_string().as_bytes())?;
    Ok(Some(child.wait()?.success()))
}

#[test]
fn only_a_job_that_never_got_a_runner_is_run_again() -> Result<()> {
    const OK: (&str, &str, usize) = ("ci-ok", "failure", 3);
    const LINUX: (&str, &str, usize) = ("linux", "success", 14);
    const DOCS: (&str, &str, usize) = ("docs", "skipped", 0);
    for (jobs, expected, why) in [
        (
            &[LINUX, DOCS, ("macos", "cancelled", 0), OK][..],
            true,
            "no runner for macOS, all else well",
        ),
        (
            &[LINUX, ("macos", "failure", 8), OK],
            false,
            "a macOS test failed",
        ),
        (
            &[("linux", "failure", 14), ("macos", "cancelled", 0), OK],
            false,
            "a real failure beside it",
        ),
        (
            &[("macos", "cancelled", 5), OK],
            false,
            "cancelled while it ran, by a person or its timeout",
        ),
        (&[LINUX, OK], false, "ci-ok alone"),
        (&[LINUX, DOCS], false, "nothing went wrong"),
    ] {
        let Some(again) = would_rerun(jobs)? else {
            return Ok(());
        };
        assert_eq!(again, expected, "{why}");
    }
    Ok(())
}

#[test]
fn a_resumed_release_replaces_the_hashes_in_its_notes() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("strobe-checksums-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let (body, first, second) = (dir.join("body"), dir.join("a.sha256"), dir.join("b.sha256"));
    fs::write(&body, "Above\n\n<!-- STROBE-CHECKSUMS -->\n\nBelow\n")?;
    fs::write(&first, "1111  strobe.zip\n")?;
    fs::write(&second, "2222  strobe.zip\n")?;
    let filled = run("release-checksums.sh", &[&body, &first], "")?;
    if let Some(filled) = &filled {
        fs::write(&body, filled)?;
    }
    let again = run("release-checksums.sh", &[&body, &second, &first], "")?;
    fs::write(&body, "No marker\n")?;
    let bare = run("release-checksums.sh", &[&body, &first], "")?;
    fs::remove_dir_all(&dir)?;
    let (Some(filled), Some(again), Some(bare)) = (filled, again, bare) else {
        return Ok(());
    };
    let expected = |sums: &str| {
        format!(
            "Above\n\n<!-- STROBE-CHECKSUMS -->\n```\n{sums}\n```\n<!-- /STROBE-CHECKSUMS -->\n\nBelow\n"
        )
    };
    assert_eq!(filled, expected("1111  strobe.zip"), "the first run");
    assert_eq!(
        again,
        expected("2222  strobe.zip\n1111  strobe.zip"),
        "a second run's hashes take the place of the first's"
    );
    assert_eq!(bare, "No marker\n", "a body without the marker");
    Ok(())
}

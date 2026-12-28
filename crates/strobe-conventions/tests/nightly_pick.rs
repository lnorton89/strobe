// ============================================================================
// Module:       nightly_pick (integration test)
// Description:  `.github/scripts/nightly-pick.sh`, run on small repositories:
//               which commit a nightly is built from, and when there is none.
//
// Dependencies: anyhow; git, bash, .github/scripts/nightly-pick.sh
// ============================================================================

//! `nightly.yml` publishes without anyone's approval, so what it picks is
//! checked here (D1370): the newest commit CI passed on and never master's
//! tip as such, nothing when nothing that ships changed, and never a commit
//! older than what people already have.

use anyhow::{Context as _, Result, ensure};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The bash to run the script with. On Windows it is Git's: a bare `bash`
/// there is WSL's, or nothing.
fn bash() -> &'static str {
    if cfg!(windows) {
        "C:/Program Files/Git/bin/bash.exe"
    } else {
        "bash"
    }
}

/// A repository of its own, with one release, `v0.1.0`, on its first commit.
struct Repo {
    dir: PathBuf,
}

impl Repo {
    fn new(name: &str) -> Result<Self> {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("nightly-pick-{name}"));
        if dir.exists() {
            fs::remove_dir_all(&dir)?;
        }
        fs::create_dir_all(&dir)?;
        let repo = Self { dir };
        repo.git(&["init", "--quiet", "--initial-branch=master"])?;
        repo.commit("src/main.rs", "first")?;
        repo.git(&["tag", "v0.1.0"])?;
        Ok(repo)
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        let output = Command::new("git")
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(args)
            .current_dir(&self.dir)
            .output()
            .context("git did not start")?;
        ensure!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?.trim().to_owned())
    }

    /// Writes `text` to `path`, commits it, and returns the commit.
    fn commit(&self, path: &str, text: &str) -> Result<String> {
        let file = self.dir.join(path);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(file, text)?;
        self.git(&["add", path])?;
        self.git(&["commit", "--quiet", "-m", text])?;
        self.git(&["rev-parse", "HEAD"])
    }

    /// Tags `commit` as the nightly of the day before.
    fn nightly(&self, commit: &str) -> Result<String> {
        let tag = format!("nightly-20261226-{}", short(commit));
        self.git(&["tag", &tag, commit])?;
        Ok(tag)
    }

    /// What the script prints on 2026-12-27, or `None` where there is no
    /// bash, which only a developer's machine may lack.
    fn pick(&self, green: &[&str], nightlies: &[&str], force: bool) -> Result<Option<String>> {
        if cfg!(windows) && !Path::new(bash()).exists() {
            ensure!(std::env::var_os("CI").is_none(), "CI has no {}", bash());
            eprintln!("skipped: no {}", bash());
            return Ok(None);
        }
        // Inside `.git`, so the lists are no part of the repository.
        fs::write(self.dir.join(".git/green"), lines(green))?;
        fs::write(self.dir.join(".git/nightlies"), lines(nightlies))?;
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.github/scripts/nightly-pick.sh")
            .to_string_lossy()
            .replace('\\', "/");
        let output = Command::new(bash())
            .args([&script, ".git/green", ".git/nightlies"])
            .args(["v0.1.0", "20261227", if force { "true" } else { "false" }])
            .current_dir(&self.dir)
            .output()
            .context("bash did not start")?;
        ensure!(
            output.status.success(),
            "the script failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(Some(String::from_utf8(output.stdout)?))
    }
}

fn lines(of: &[&str]) -> String {
    of.iter().map(|line| format!("{line}\n")).collect()
}

fn short(hash: &str) -> &str {
    hash.get(..8).unwrap_or(hash)
}

/// Whether the script picked nothing, and said `because`.
fn skipped(said: &str, because: &str) -> bool {
    said.starts_with("build=false\nreason=") && said.contains(because)
}

#[test]
fn the_newest_commit_ci_passed_on_is_built_not_the_tip() -> Result<()> {
    let repo = Repo::new("newest")?;
    let old = repo.commit("src/main.rs", "second")?;
    let passed = repo.commit("src/main.rs", "third")?;
    repo.commit("src/main.rs", "the tip, still running")?;
    if let Some(said) = repo.pick(&[&old, &passed], &[], false)? {
        let expected = format!(
            "build=true\nsha={passed}\ntag=nightly-20261227-{}\nchannel=nightly-20261227\n\
             previous=\nstable=v0.1.0\n",
            short(&passed)
        );
        assert_eq!(said, expected, "the first nightly has none before it");
    }
    let last = repo.nightly(&old)?;
    if let Some(said) = repo.pick(&[&passed], &["angle-159-a7c66904", &last], false)? {
        assert!(
            said.contains(&format!("\nprevious={old}\n")),
            "the notes start from the nightly before: {said}"
        );
    }
    Ok(())
}

#[test]
fn a_night_with_nothing_that_ships_has_no_build_unless_forced() -> Result<()> {
    let repo = Repo::new("nothing")?;
    let last = repo.commit("src/main.rs", "second")?;
    let tag = repo.nightly(&last)?;
    if let Some(said) = repo.pick(&[&last], &[&tag], false)? {
        assert!(
            skipped(&said, "Nothing that ships"),
            "the same commit: {said}"
        );
    }
    repo.commit("docs/page.html", "a document")?;
    let words = repo.commit("README.md", "words")?;
    if let Some(said) = repo.pick(&[&words], &[&tag], false)? {
        assert!(skipped(&said, "Nothing that ships"), "words only: {said}");
    }
    if let Some(said) = repo.pick(&[&words], &[&tag], true)? {
        assert!(said.starts_with("build=true"), "forced: {said}");
    }
    // How the zip is made counts, though it is under .github.
    let packed = repo.commit(".github/actions/windows-package/action.yml", "steps")?;
    if let Some(said) = repo.pick(&[&packed], &[&tag], false)? {
        assert!(said.starts_with("build=true"), "the packaging: {said}");
    }
    Ok(())
}

#[test]
fn a_release_since_the_last_nightly_is_not_built_again_as_one() -> Result<()> {
    let repo = Repo::new("release")?;
    let last = repo.commit("src/main.rs", "second")?;
    let tag = repo.nightly(&last)?;
    let released = repo.commit("src/main.rs", "the release")?;
    repo.git(&["tag", "--force", "v0.1.0", &released])?;
    if let Some(said) = repo.pick(&[&released], &[&tag], false)? {
        assert!(skipped(&said, "Nothing that ships"), "it is out: {said}");
    }
    Ok(())
}

#[test]
fn what_people_have_is_never_followed_by_something_older() -> Result<()> {
    let repo = Repo::new("older")?;
    let old = repo.commit("src/main.rs", "second")?;
    let last = repo.commit("src/main.rs", "third")?;
    let tag = repo.nightly(&last)?;
    if let Some(said) = repo.pick(&[&old], &[&tag], true)? {
        assert!(
            skipped(&said, "is older than nightly-"),
            "a nightly: {said}"
        );
    }
    repo.git(&["tag", "--force", "v0.1.0", &last])?;
    if let Some(said) = repo.pick(&[&old], &[], true)? {
        assert!(skipped(&said, "is older than v0.1.0"), "a release: {said}");
    }
    if let Some(said) = repo.pick(&[], &[], true)? {
        assert!(skipped(&said, "CI passed on none"), "nothing green: {said}");
    }
    let same_day = format!("nightly-20261227-{}", short(&last));
    if let Some(said) = repo.pick(&[&last], &[&same_day], true)? {
        assert!(skipped(&said, "already published"), "final: {said}");
    }
    Ok(())
}

#[test]
fn a_commit_with_other_workflows_than_master_waits() -> Result<()> {
    let repo = Repo::new("workflows")?;
    let passed = repo.commit("src/main.rs", "second")?;
    repo.commit(".github/workflows/ci.yml", "a changed workflow")?;
    if let Some(said) = repo.pick(&[&passed], &[], true)? {
        assert!(
            skipped(&said, "has other workflows than master"),
            "GitHub would refuse the release: {said}"
        );
    }
    Ok(())
}

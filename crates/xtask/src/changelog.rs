// ============================================================================
// Module:       xtask::changelog
// Description:  Regenerates CHANGELOG.md from the git history, grouping
//               conventional-commit subjects under the release tag that
//               shipped them.
//
// Dependencies: anyhow; std::process::Command (shells out to git). No crates
//               beyond what the workspace already pulls in — the calendar
//               conversion is inlined rather than adding a date crate.
// ============================================================================

//! `cargo xtask changelog`: the changelog is derived, not authored.
//!
//! Regenerate the file:
//!
//! ```sh
//! cargo xtask changelog
//! ```
//!
//! check the committed file against the history without rewriting it:
//!
//! ```sh
//! cargo xtask changelog --check
//! ```
//!
//! or write the section for a release that is *about to be tagged*, so
//! the tag can be placed on a commit whose changelog is already final:
//!
//! ```sh
//! cargo xtask changelog --release v0.2.0
//! ```
//!
//! This is a port of rustaman's `examples/changelog.rs`, with the same
//! behaviour and the same file format, so the two repositories' changelogs
//! read and check identically. What differs is where it lives (a workspace
//! tool rather than an example of one package), the repository URL (read
//! from the workspace manifest rather than hard-coded), and that it has
//! unit tests.
//!
//! `--release` exists because of rustaman's `v0.2.1`: the tag was placed
//! first and the changelog regenerated after, so the tag — and the source
//! archives GitHub serves for it, forever — carried a changelog listing the
//! whole release under `Unreleased`. Writing the section before tagging
//! means the tagged tree is the finished one. The commit that adds the
//! generated changelog cannot list itself (its hash does not exist while
//! the file is being written), which is why commits touching only
//! `CHANGELOG.md` are excluded from every section, on the generate and
//! check paths alike — the two must always agree.
//!
//! Every entry is a conventional-commit subject (`fix:`, `feat:`,
//! `refactor:` …) resolved against `git tag`, so the released sections
//! cannot say something the history does not. A hand-maintained changelog
//! drifts silently, and the drift is only ever discovered on release day.
//!
//! Consequences worth knowing before you edit the file by hand:
//!
//! - **Released sections are rewritten on every run.** Prose added to one
//!   is lost the next time this runs. If a release needs a human summary,
//!   the place for it is the GitHub release body.
//! - **`Unreleased` lists nothing; it links to what is not released.** The
//!   file is committed at a release, so a list there was wrong from the next
//!   merge on (it said "nothing yet" 41 commits after v0.7.1). It names the
//!   comparison with `master` and the nightly builds, whose notes
//!   (`cargo xtask nightly-notes`) are the list (D1370). `--check` compares
//!   released sections only.
//! - **A `(#123)` in a subject becomes a link.** GitHub links a bare number
//!   in a release body, and not in a file of the repository (D1370).
//! - **Merge commits are not listed.** `git log --no-merges` drops them:
//!   their subjects (`Merge pull request #1 …`) are not conventional, and
//!   the commits they bring in are listed individually, so nothing a merge
//!   carried is lost. A *squash* merge is a single ordinary commit and is
//!   listed under whatever type its subject carries — so a squashed PR
//!   title should be a conventional subject too.
//! - **A version tag no branch can reach is a hard error under `--check`.**
//!   Each release is computed as `<previous>..<tag>`, so a tag left
//!   pointing at an amended-away commit makes every range from there on
//!   wrong. See [`orphan_report`] for the symptom and the fix.
//! - **A withdrawn tag is not a release.** A tag whose release was rejected
//!   before anyone could download it stays where it is, because tags are
//!   never moved, and is listed in `CHANGELOG.withdrawn`. The next release
//!   then reaches back past it, and says so (D1217).

use anyhow::{Context as _, Result, anyhow, bail};
use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

/// The generated file, relative to the workspace root.
pub(crate) const CHANGELOG: &str = "CHANGELOG.md";

/// Heading for commits that have not shipped in a tagged release yet.
const UNRELEASED: &str = "## [Unreleased]";

/// Field separator for `git log --format`. `%x1f` is the ASCII unit
/// separator, which cannot occur in a commit subject.
const SEP: char = '\u{1f}';

/// Conventional-commit types, in the order their sections appear within a
/// release, mapped to the heading each lands under.
///
/// Anything whose subject does not parse as a conventional commit falls to
/// `Other`.
pub(crate) const SECTIONS: &[(&str, &[&str])] = &[
    ("Added", &["feat"]),
    ("Fixed", &["fix"]),
    ("Performance", &["perf"]),
    ("Changed", &["refactor", "style"]),
    ("Documentation", &["docs"]),
    ("Internal", &["build", "ci", "chore"]),
    ("Tests", &["test"]),
];

/// Heading for breaking changes, which lead a release regardless of the
/// type they were committed under.
pub(crate) const BREAKING: &str = "Breaking changes";

/// Heading for subjects that are not conventional commits.
pub(crate) const OTHER: &str = "Other";

/// One commit, already parsed into the pieces a changelog line needs.
pub(crate) struct Commit {
    pub(crate) hash: String,
    pub(crate) short: String,
    /// The heading this commit belongs under.
    pub(crate) section: &'static str,
    /// The `(scope)` of a conventional commit, if it carried one.
    pub(crate) scope: Option<String>,
    /// The subject with the `type(scope):` prefix stripped.
    pub(crate) summary: String,
}

/// One tagged release and everything that landed since the previous tag.
pub(crate) struct Release {
    /// The tag as git spells it, e.g. `v0.2.0`.
    pub(crate) tag: String,
    /// The tag without its leading `v`, e.g. `0.2.0`.
    version: String,
    /// Committer date of the tagged commit, `YYYY-MM-DD`.
    date: String,
    /// The tag this release is compared against, if any.
    previous: Option<String>,
    /// Tags between the two that were never published, oldest first.
    withdrawn: Vec<Withdrawn>,
    commits: Vec<Commit>,
}

/// A version that was tagged and never published (D1217).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Withdrawn {
    tag: String,
    /// Why, as the end of a sentence.
    reason: String,
}

/// Entry point for `cargo xtask changelog [--check | --release <version>]`.
///
/// Must run from the workspace root, which `main` arranges.
pub(crate) fn run(check: bool, release: Option<&str>) -> Result<()> {
    if check && release.is_some() {
        bail!("--check and --release are mutually exclusive");
    }
    if !Path::new("Cargo.toml").is_file() {
        bail!("run this from the workspace root, where Cargo.toml lives");
    }
    let manifest = fs::read_to_string("Cargo.toml").context("failed to read Cargo.toml")?;
    let repo = repository_url(&manifest)?;

    let mut releases = releases()?;

    // An orphaned tag makes every range below wrong, so it is reported
    // before any mismatch it would itself have caused.
    let orphaned = orphaned_tags(&releases)?;

    if check {
        if !orphaned.is_empty() {
            bail!("{}", orphan_report(&orphaned));
        }
        let existing = fs::read_to_string(CHANGELOG)
            .with_context(|| format!("{CHANGELOG} is missing; run `cargo xtask changelog`"))?;
        // A leading section whose tag does not exist yet is the pre-tag
        // release flow in progress, not drift — but it only passes if it
        // is exactly the release about to be cut: version newer than the
        // latest tag, matching Cargo.toml, content matching the history.
        if let Some(version) = pending_version(&existing, &releases) {
            let pending = pending_release(&version, &releases, &manifest).with_context(|| {
                format!(
                    "{CHANGELOG} has a [{version}] section but no such tag exists, \
                     and it does not validate as a release about to be cut"
                )
            })?;
            releases.insert(0, pending);
        }
        let generated = render(&releases, &repo);
        if released_only(&existing) == released_only(&generated) {
            println!("{CHANGELOG} matches the git history.");
            return Ok(());
        }
        bail!(
            "{CHANGELOG} is out of date with the git history.\n\
             Regenerate it with `cargo xtask changelog` and commit the result."
        );
    }

    let unreleased = match release {
        // The pending release takes everything that was unreleased.
        Some(version) => {
            let pending = pending_release(version, &releases, &manifest)?;
            releases.insert(0, pending);
            0
        }
        None => match releases.first() {
            Some(latest) => commits(&format!("{}..HEAD", latest.tag))?.len(),
            None => commits("HEAD")?.len(),
        },
    };
    let generated = render(&releases, &repo);

    // A warning rather than an error on this path: the file still gets
    // written, so you are not locked out of regenerating while you sort the
    // tag out. `--check` is where it becomes a build failure.
    if !orphaned.is_empty() {
        eprintln!("warning: {}", orphan_report(&orphaned));
    }

    fs::write(CHANGELOG, &generated).with_context(|| format!("failed to write {CHANGELOG}"))?;
    println!(
        "wrote {CHANGELOG}: {} release(s), {unreleased} unreleased commit(s).",
        releases.len()
    );
    Ok(())
}

/// Runs git and returns its stdout, turning a non-zero exit into an error
/// rather than an empty string that would silently produce a blank section.
pub(crate) fn git(args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .args(args)
        .output()
        .with_context(|| format!("failed to run `git {}`", args.join(" ")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("`git {}` failed: {}", args.join(" "), stderr.trim());
    }

    String::from_utf8(output.stdout)
        .with_context(|| format!("`git {}` printed invalid UTF-8", args.join(" ")))
}

/// The `[workspace.package]` table's lines, without the header.
fn workspace_package_lines(manifest: &str) -> impl Iterator<Item = &str> {
    manifest
        .lines()
        .skip_while(|line| line.trim() != "[workspace.package]")
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with('['))
}

/// A `key = "value"` entry of `[workspace.package]`.
fn workspace_package_value(manifest: &str, key: &str) -> Option<String> {
    workspace_package_lines(manifest).find_map(|line| {
        let (name, value) = line.split_once('=')?;
        if name.trim() != key {
            return None;
        }
        Some(strip_comment(value).trim().trim_matches('"').to_owned())
    })
}

/// `value` without a trailing `# comment`; a `#` inside quotes is text.
fn strip_comment(value: &str) -> &str {
    let mut quoted = false;
    let mut escaped = false;
    for (at, c) in value.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '#' if !quoted => return &value[..at],
            _ => {}
        }
    }
    value
}

/// The repository URL used for commit and compare links: the workspace
/// manifest's `repository` field, with any trailing slash or `.git` cut.
pub(crate) fn repository_url(manifest: &str) -> Result<String> {
    let url = workspace_package_value(manifest, "repository")
        .ok_or_else(|| anyhow!("Cargo.toml has no `repository` in [workspace.package]"))?;
    Ok(url
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .to_owned())
}

/// Every version tag, newest release first.
pub(crate) fn releases() -> Result<Vec<Release>> {
    let mut tags: Vec<(String, (u64, u64, u64))> = Vec::new();
    for line in git(&["tag", "--list"])?.lines() {
        let tag = line.trim();
        if tag.is_empty() {
            continue;
        }
        if let Some(version) = parse_version(tag) {
            tags.push((tag.to_string(), version));
        }
    }

    let withdrawn = withdrawn()?;
    tags.retain(|(tag, _)| !withdrawn.iter().any(|w| w.tag == *tag));

    // Oldest first, so each tag knows the one it follows.
    tags.sort_by_key(|(_, version)| *version);

    let mut releases = Vec::new();
    for (index, (tag, _)) in tags.iter().enumerate() {
        let previous = index
            .checked_sub(1)
            .and_then(|i| tags.get(i))
            .map(|(t, _)| t.clone());
        let range = match &previous {
            Some(prev) => format!("{prev}..{tag}"),
            // The first release reaches back to the root commit.
            None => tag.clone(),
        };
        releases.push(Release {
            version: tag.trim_start_matches('v').to_string(),
            date: tag_date(tag)?,
            withdrawn: withdrawn_between(&withdrawn, previous.as_deref(), tag),
            previous,
            commits: commits(&range)?,
            tag: tag.clone(),
        });
    }

    // Newest first, which is the order a changelog is read in.
    releases.reverse();
    Ok(releases)
}

/// The file of tags that were never published, at the workspace root.
const WITHDRAWN: &str = "CHANGELOG.withdrawn";

/// The versions that were tagged and never published: one per line,
/// `vX.Y.Z <why>`; `#` starts a comment.
fn withdrawn() -> Result<Vec<Withdrawn>> {
    if !Path::new(WITHDRAWN).exists() {
        return Ok(Vec::new());
    }
    let text =
        fs::read_to_string(WITHDRAWN).with_context(|| format!("could not read {WITHDRAWN}"))?;
    parse_withdrawn(&text)
}

/// [`withdrawn`]'s parser, oldest version first.
fn parse_withdrawn(text: &str) -> Result<Vec<Withdrawn>> {
    let mut out = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match line.split_once(' ') {
            Some((tag, reason)) if tag.starts_with('v') && parse_version(tag).is_some() => {
                out.push(Withdrawn {
                    tag: tag.to_owned(),
                    reason: reason.trim().to_owned(),
                });
            }
            _ => bail!("{WITHDRAWN}:{}: expected `vX.Y.Z <why>`", number + 1),
        }
    }
    out.sort_by_key(|w| parse_version(&w.tag));
    Ok(out)
}

/// The withdrawn versions a release takes in: newer than `previous`, older
/// than `tag`.
fn withdrawn_between(all: &[Withdrawn], previous: Option<&str>, tag: &str) -> Vec<Withdrawn> {
    let from = previous.and_then(parse_version);
    let to = parse_version(tag);
    all.iter()
        .filter(|w| {
            let version = parse_version(&w.tag);
            version > from && version < to
        })
        .cloned()
        .collect()
}

/// Every ref a tag is reachable from.
///
/// Empty means the tag points into history that no branch can reach — the
/// tagged commit was amended or rebased afterwards, and the tag was left
/// behind pointing at the discarded copy. The symptom is the release's own
/// commit showing up under `Unreleased`, because `<tag>..HEAD` spans a
/// fork rather than a range.
fn refs_containing(tag: &str) -> Result<Vec<String>> {
    let refs = git(&[
        "for-each-ref",
        "--contains",
        tag,
        "--format=%(refname)",
        "refs/heads",
        "refs/remotes",
    ])?;
    Ok(refs
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect())
}

/// Version tags pointing at unreachable commits.
///
/// A checkout with no branch refs at all cannot answer the question, so
/// this reports nothing rather than condemning every tag — better to skip
/// the check than to fail a build for the shape of its clone.
fn orphaned_tags(releases: &[Release]) -> Result<Vec<String>> {
    let all_refs = git(&[
        "for-each-ref",
        "--format=%(refname)",
        "refs/heads",
        "refs/remotes",
    ])?;
    if all_refs.trim().is_empty() {
        return Ok(Vec::new());
    }

    let mut orphaned = Vec::new();
    for release in releases {
        if refs_containing(&release.tag)?.is_empty() {
            orphaned.push(release.tag.clone());
        }
    }
    Ok(orphaned)
}

/// What to tell someone who has just grown an orphaned tag.
fn orphan_report(tags: &[String]) -> String {
    let list = tags.join(", ");
    format!(
        "{list} point(s) at a commit no branch can reach.\n\
         A tag was placed, then the commit under it was amended or rebased, so the tag \
         now describes history that was thrown away. Every range computed from it is wrong.\n\
         \n\
         Re-point it at the commit that actually shipped, then force-push:\n\
         \n\
         \x20   git tag -f -a <tag> <commit> -m \"strobe <tag>\"\n\
         \x20   git push --force origin refs/tags/<tag>\n\
         \n\
         Pushing a `v*` tag re-triggers .github/workflows/release.yml. If the release is \
         already published, that run fails at `Create draft release` and changes nothing \
         (D521); the red run is expected."
    )
}

/// `v1.2.3` or `1.2.3` into a comparable tuple. Anything else is not a
/// release tag and is skipped rather than guessed at.
fn parse_version(tag: &str) -> Option<(u64, u64, u64)> {
    let mut parts = tag.trim_start_matches('v').split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Committer time of the commit a tag points at, as a UTC date.
/// `^{commit}` dereferences an annotated tag, so both tag styles give
/// the same answer.
///
/// UTC rather than the committer's recorded offset, so the date
/// `--release` writes *before* the tag exists (from the wall clock, in
/// UTC) is the same date this reads back after the tag exists — with
/// local dates, a release cut near midnight in a non-UTC timezone would
/// fail its own `--check`.
fn tag_date(tag: &str) -> Result<String> {
    let spec = format!("{tag}^{{commit}}");
    let seconds: u64 = git(&["log", "-1", "--format=%ct", &spec])?
        .trim()
        .parse()
        .with_context(|| format!("{tag} has an unreadable committer timestamp"))?;
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
    Ok(utc_date(time))
}

/// A `SystemTime` as a `YYYY-MM-DD` UTC date.
///
/// UTC on both the generate and the check path, so a tag pushed on one
/// side of midnight cannot disagree with a check run on the other. The
/// check compares headings with the date stripped anyway, but a
/// regeneration that flipped the date for no reason would show up as a
/// diff in every release section at once.
pub(crate) fn utc_date(time: std::time::SystemTime) -> String {
    let Ok(elapsed) = time.duration_since(std::time::UNIX_EPOCH) else {
        // Before 1970. Not reachable from a git committer timestamp, and a
        // wrong date is better than a panic in a tool whose whole job is
        // to be run unattended in CI.
        return "1970-01-01".to_owned();
    };
    let days = (elapsed.as_secs() / 86_400) as i64;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Public-domain "days since the Unix epoch" into (year, month, day) on
/// the proleptic Gregorian calendar, by Howard Hinnant.
///
/// Reproduced here rather than pulled from a date crate: this is the
/// only place in the workspace that needs a calendar, and `chrono` or
/// `time` would be one more dependency audited by `cargo deny` for one
/// function.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = (shifted - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// The section for a release that is about to be tagged: everything
/// since the latest tag, dated today, under the version the tag will
/// carry — so the tag can then be placed on a tree whose changelog is
/// already finished. See the module docs for the incident this exists to
/// prevent.
fn pending_release(version: &str, releases: &[Release], manifest: &str) -> Result<Release> {
    let tag = if version.starts_with('v') {
        version.to_string()
    } else {
        format!("v{version}")
    };
    let Some(parsed) = parse_version(&tag) else {
        bail!("`{version}` is not a version; expected something like v0.2.0");
    };
    if git(&["tag", "--list", &tag])?.trim() == tag {
        bail!("{tag} already exists — regenerate without `--release` instead");
    }
    if let Some(latest) = releases.first()
        && parse_version(&latest.tag).is_some_and(|latest_version| parsed <= latest_version)
    {
        bail!("{tag} is not newer than the latest tag, {}", latest.tag);
    }
    let withdrawn = withdrawn()?;
    if let Some(burnt) = withdrawn
        .iter()
        .find(|w| parse_version(&w.tag).is_some_and(|version| parsed <= version))
    {
        bail!(
            "{tag} is not newer than {}, which {WITHDRAWN} says was tagged and never published",
            burnt.tag
        );
    }
    // The version bump commits first (see CONTRIBUTING.md), so a
    // mismatch here means the release is being cut against the wrong
    // tree — with the bump forgotten, or under the wrong number.
    let declared = workspace_package_value(manifest, "version")
        .ok_or_else(|| anyhow!("Cargo.toml has no `version` in [workspace.package]"))?;
    let wanted = tag.trim_start_matches('v');
    if declared != wanted {
        bail!(
            "Cargo.toml says `version = \"{declared}\"` but the release being cut is {tag}; \
             bump the version first"
        );
    }

    let range = match releases.first() {
        Some(latest) => format!("{}..HEAD", latest.tag),
        None => "HEAD".to_string(),
    };
    Ok(Release {
        withdrawn: withdrawn_between(&withdrawn, releases.first().map(|r| r.tag.as_str()), &tag),
        version: wanted.to_string(),
        date: utc_date(std::time::SystemTime::now()),
        previous: releases.first().map(|r| r.tag.clone()),
        commits: commits(&range)?,
        tag,
    })
}

/// Parsed commits in a revision range, newest first. Merges are excluded —
/// they carry no subject of their own worth listing. So are commits that
/// touch only `CHANGELOG.md`: the changelog commit a release produces
/// cannot list itself (its hash does not exist while the file is being
/// generated), so such commits are defined out of every section instead,
/// which keeps the generate and check paths in exact agreement. A commit
/// that changes no file at all is kept: it has a subject worth listing.
pub(crate) fn commits(range: &str) -> Result<Vec<Commit>> {
    // No pathspec: one would switch on git's history simplification and,
    // with an exclusion, drop empty commits, which touch no path. The files
    // each commit changed are read instead, and judged by `skips`.
    let format = format!("--format={RECORD}%H{SEP}%s");
    let log = git(&["log", "--no-merges", &format, "--name-only", range])?;

    let corrected = corrections()?;
    let mut commits = Vec::new();
    for (hash, subject) in parse_log(&log) {
        let subject = corrected
            .get(&hash)
            .map_or(subject.as_str(), String::as_str);
        commits.push(parse_subject(&hash, subject));
    }
    Ok(commits)
}

/// Starts each commit in a `--name-only` log.
const RECORD: char = '\u{1e}';

/// The (hash, subject) of each commit in a `--name-only` log that is not
/// a commit of `CHANGELOG.md` alone.
fn parse_log(log: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for record in log.split(RECORD).filter(|record| !record.trim().is_empty()) {
        let mut lines = record.lines();
        let Some(head) = lines.next() else { continue };
        let mut fields = head.split(SEP);
        let (Some(hash), Some(subject)) = (fields.next(), fields.next()) else {
            continue;
        };
        let files: Vec<&str> = lines
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        if !files.is_empty() && files.iter().all(|file| is_release_paperwork(file)) {
            continue;
        }
        out.push((hash.to_owned(), subject.to_owned()));
    }
    out
}

/// The folder of a release's notes (D997), written after the changelog and
/// committed beside it.
pub(crate) const RELEASE_NOTES_DIR: &str = "docs/release-notes";

/// Whether a path is the changelog or a release's notes: the two files a
/// release commit writes about the commits before it, which therefore
/// cannot be listed in them (the notes embed the changelog section).
pub(crate) fn is_release_paperwork(file: &str) -> bool {
    file == CHANGELOG
        || file
            .strip_prefix(RELEASE_NOTES_DIR)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The file of corrected subjects, at the workspace root.
const CORRECTIONS: &str = "CHANGELOG.corrections";

/// Subjects to use instead of a commit's own, by full hash. A pushed
/// commit cannot be reworded without rewriting every hash after it, which
/// the release rules forbid, so a subject that is wrong (a decision number
/// that moved before merging) is corrected here instead. One correction per
/// line, `<40-hex hash> <subject>`; `#` starts a comment.
fn corrections() -> Result<BTreeMap<String, String>> {
    let Ok(text) = std::fs::read_to_string(CORRECTIONS) else {
        return Ok(BTreeMap::new());
    };
    parse_corrections(&text)
}

/// [`corrections`]'s parser.
fn parse_corrections(text: &str) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((hash, subject)) = line.split_once(' ') else {
            bail!("{CORRECTIONS}:{}: expected `<hash> <subject>`", number + 1);
        };
        if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!(
                "{CORRECTIONS}:{}: `{hash}` is not a full commit hash",
                number + 1
            );
        }
        out.insert(hash.to_ascii_lowercase(), subject.trim().to_owned());
    }
    Ok(out)
}

/// How many characters of a commit's hash the changelog shows.
const SHORT_HASH: usize = 7;

/// The first [`SHORT_HASH`] characters of `hash`. Fixed, not git's `%h`:
/// git lengthens its abbreviation as a repository grows, so a clone with
/// more objects (a long-lived local checkout) wrote 8 characters where CI's
/// clone and the committed file have 7, and `--check` failed on every
/// released entry.
fn short_hash(hash: &str) -> &str {
    hash.get(..SHORT_HASH).unwrap_or(hash)
}

/// Splits a `type(scope)!: summary` subject into its parts, falling back to
/// the `Other` section for anything that is not a conventional commit.
fn parse_subject(hash: &str, subject: &str) -> Commit {
    let short = short_hash(hash);
    let plain = Commit {
        hash: hash.to_string(),
        short: short.to_string(),
        section: OTHER,
        scope: None,
        summary: subject.trim().to_string(),
    };

    let Some((head, rest)) = subject.split_once(':') else {
        return plain;
    };
    let summary = rest.trim();
    if summary.is_empty() {
        return plain;
    }

    // A trailing `!` is the conventional-commit marker for a breaking change.
    let breaking = head.ends_with('!');
    let head = head.strip_suffix('!').unwrap_or(head);

    let (kind, scope) = match head.split_once('(') {
        Some((kind, scope)) => match scope.strip_suffix(')') {
            Some(scope) if !scope.is_empty() => (kind, Some(scope.to_string())),
            // `feat(unclosed: ...` is not a conventional commit.
            _ => return plain,
        },
        None => (head, None),
    };

    if kind.is_empty() || !kind.chars().all(|c| c.is_ascii_lowercase()) {
        return plain;
    }

    let section = if breaking {
        BREAKING
    } else {
        let mut found = OTHER;
        for (heading, kinds) in SECTIONS {
            if kinds.contains(&kind) {
                found = heading;
                break;
            }
        }
        found
    };

    Commit {
        hash: hash.to_string(),
        short: short.to_string(),
        section,
        scope,
        summary: summary.to_string(),
    }
}

/// The full file, preamble through link references.
fn render(releases: &[Release], repo: &str) -> String {
    let mut out = String::new();

    out.push_str("# Changelog\n\n");
    out.push_str("All notable changes to Strobe, newest first.\n\n");
    out.push_str(
        "**This file is generated.** It is rebuilt from the git history by\n\
         `cargo xtask changelog`, so released sections are rewritten in\n\
         place and edits to them do not survive. See `CONTRIBUTING.md`.\n\n",
    );
    out.push_str(
        "The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),\n\
         and the project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).\n",
    );

    out.push('\n');
    out.push_str(UNRELEASED);
    out.push_str(&unreleased_pointer(
        releases.first().map(|release| release.tag.as_str()),
        repo,
    ));

    for release in releases {
        out.push_str(&format!("\n## [{}] - {}\n", release.version, release.date));
        for w in &release.withdrawn {
            out.push_str(&format!(
                "\n{} was tagged but never published: {}. Its changes are listed here.\n",
                w.tag, w.reason
            ));
        }
        if release.commits.is_empty() {
            out.push_str("\nNo commits recorded against this tag.\n");
        } else {
            push_sections(&mut out, &release.commits, repo);
        }
    }

    push_links(&mut out, releases, repo);
    out
}

/// What `Unreleased` says: where to read the list, which this file cannot
/// hold without being wrong at the next merge (D1370).
fn unreleased_pointer(latest: Option<&str>, repo: &str) -> String {
    let changes = match latest {
        Some(tag) => format!("[every change since {tag}]({repo}/compare/{tag}...master)"),
        None => format!("[every change so far]({repo}/commits/master)"),
    };
    format!(
        "\n\nThis file is written when a release is made. For what is on `master` now, see\n\
         {changes},\n\
         or the notes of the newest [nightly build]({repo}/releases?q=nightly).\n"
    )
}

/// `text` with each `(#123)` made a link to that pull request. GitHub does
/// not link a bare number in a repository's own files.
fn link_pull_requests(text: &str, repo: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("(#") {
        out.push_str(before);
        match after.split_once(')') {
            Some((number, tail))
                if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) =>
            {
                out.push_str(&format!("([#{number}]({repo}/pull/{number}))"));
                rest = tail;
            }
            _ => {
                out.push_str("(#");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The `### Heading` blocks for one release, in `SECTIONS` order, skipping
/// any heading nothing landed under.
pub(crate) fn push_sections<C: Borrow<Commit>>(out: &mut String, commits: &[C], repo: &str) {
    let mut order: Vec<&str> = vec![BREAKING];
    order.extend(SECTIONS.iter().map(|(heading, _)| *heading));
    order.push(OTHER);

    for heading in order {
        let matching: Vec<&Commit> = commits
            .iter()
            .map(Borrow::borrow)
            .filter(|c: &&Commit| c.section == heading)
            .collect();
        if matching.is_empty() {
            continue;
        }
        out.push_str(&format!("\n### {heading}\n\n"));
        for commit in matching {
            let scope = match &commit.scope {
                Some(scope) => format!("**{scope}:** "),
                None => String::new(),
            };
            out.push_str(&format!(
                "- {scope}{} ([`{}`]({repo}/commit/{}))\n",
                link_pull_requests(&commit.summary, repo),
                commit.short,
                commit.hash
            ));
        }
    }
}

/// Markdown link references, so each heading above is a link to the diff
/// that produced it.
fn push_links(out: &mut String, releases: &[Release], repo: &str) {
    out.push('\n');
    match releases.first() {
        Some(latest) => out.push_str(&format!(
            "[Unreleased]: {repo}/compare/{}...HEAD\n",
            latest.tag
        )),
        None => out.push_str(&format!("[Unreleased]: {repo}/commits/HEAD\n")),
    }

    for release in releases {
        match &release.previous {
            Some(previous) => out.push_str(&format!(
                "[{}]: {repo}/compare/{previous}...{}\n",
                release.version, release.tag
            )),
            None => out.push_str(&format!(
                "[{}]: {repo}/releases/tag/{}\n",
                release.version, release.tag
            )),
        }
    }
}

/// The version of the newest release section in the committed file when
/// no tag of that name exists — the pre-tag state of the release flow.
/// `None` when the newest section's tag exists (or there are no release
/// sections at all). Only the newest section may be pending: an older
/// section without a tag is plain drift and fails the comparison.
pub(crate) fn pending_version(existing: &str, releases: &[Release]) -> Option<String> {
    for line in existing.lines() {
        let Some(rest) = line.strip_prefix("## [") else {
            continue;
        };
        let Some((version, _)) = rest.split_once(']') else {
            continue;
        };
        if version == "Unreleased" {
            continue;
        }
        return (!releases.iter().any(|r| r.version == version)).then(|| version.to_string());
    }
    None
}

/// The file with its `Unreleased` section removed and release-heading
/// dates stripped, which is what `--check` compares. The `Unreleased`
/// exemption is in the module docs; dates are stripped because the
/// pre-tag section is dated by the wall clock and the post-tag one by
/// the tag, and a release cut close to UTC midnight must not fail its
/// own check over which side of it the tag landed. The next
/// regeneration refreshes the written date to the tag's.
fn released_only(text: &str) -> String {
    let mut kept = Vec::new();
    let mut skipping = false;
    for line in text.lines() {
        if line.starts_with(UNRELEASED) {
            skipping = true;
            continue;
        }
        // Any other `## ` heading ends the section, as do the link
        // references that close the file.
        if skipping && (line.starts_with("## ") || line.starts_with("[Unreleased]:")) {
            skipping = false;
        }
        if !skipping {
            kept.push(undated_heading(line));
        }
    }
    kept.join("\n")
}

/// A release heading without its ` - YYYY-MM-DD` tail; every other line
/// unchanged. Entry bullets start `- `, never `## [`, so only headings
/// can match.
fn undated_heading(line: &str) -> &str {
    if line.starts_with("## [") {
        line.split(" - ").next().unwrap_or(line)
    } else {
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrections_map_full_hashes_to_subjects_and_refuse_short_ones() -> Result<()> {
        let parsed = parse_corrections(
            "# a comment\n\n81404F1E2ED2EDD1087F6B209B60517C2F13F105 ci: right (D521)\n",
        )?;
        assert_eq!(
            parsed
                .get("81404f1e2ed2edd1087f6b209b60517c2f13f105")
                .map(String::as_str),
            Some("ci: right (D521)"),
            "a full hash, lower-cased, to its subject"
        );
        assert!(
            parse_corrections("81404f1 ci: short").is_err(),
            "an abbreviated hash would be ambiguous one day"
        );
        Ok(())
    }

    const MANIFEST: &str = "\
[workspace]
members = [\"crates/*\"]

[workspace.package]
version = \"0.3.1\"
edition = \"2024\"
repository = \"https://github.com/lnorton89/strobe.git\"

[workspace.dependencies]
version = \"not this one\"
";

    fn commit_of(subject: &str) -> Commit {
        parse_subject("0123456789abcdef", subject)
    }

    #[test]
    fn a_pull_request_number_becomes_a_link_and_nothing_else_does() {
        assert_eq!(
            link_pull_requests("a window (U-40, D1360) (#475)", "https://example.com/r"),
            "a window (U-40, D1360) ([#475](https://example.com/r/pull/475))",
            "the trailing reference"
        );
        assert_eq!(
            link_pull_requests("back (#12) and (#13)", "r"),
            "back ([#12](r/pull/12)) and ([#13](r/pull/13))",
            "each of two"
        );
        for plain in ["since #107 took it", "a (#) b", "a (#12", "colour (#fff)"] {
            assert_eq!(link_pull_requests(plain, "r"), plain, "left as it is");
        }
    }

    #[test]
    fn the_short_hash_is_seven_characters_whatever_git_would_choose() {
        let commit = commit_of("fix: anything");
        assert_eq!(commit.short, "0123456", "the first seven of the full hash");
        assert_eq!(
            short_hash("abc"),
            "abc",
            "a hash shorter than seven is kept"
        );
    }

    #[test]
    fn a_conventional_subject_is_split_into_scope_and_summary() {
        let commit = commit_of("fix(gfx): link the program once");
        assert_eq!(commit.section, "Fixed", "fix lands under Fixed");
        assert_eq!(commit.scope.as_deref(), Some("gfx"), "scope is kept");
        assert_eq!(
            commit.summary, "link the program once",
            "prefix is stripped"
        );
    }

    #[test]
    fn every_documented_type_lands_under_its_heading() {
        for (heading, kinds) in SECTIONS {
            for kind in *kinds {
                let commit = commit_of(&format!("{kind}: something"));
                assert_eq!(
                    commit.section, *heading,
                    "`{kind}:` should land under {heading}"
                );
            }
        }
    }

    #[test]
    fn a_bang_marks_a_breaking_change_whatever_the_type() {
        assert_eq!(
            commit_of("refactor(scene)!: rename PARAMS").section,
            BREAKING,
            "a trailing ! leads the release"
        );
    }

    #[test]
    fn subjects_that_are_not_conventional_fall_to_other() {
        for subject in [
            "Merge pull request #1: deep agent research",
            "just words",
            "feat(unclosed: oops",
            "Feat: capitalised type",
            "feat:",
            ": no type",
        ] {
            assert_eq!(
                commit_of(subject).section,
                OTHER,
                "`{subject}` is not a conventional commit"
            );
        }
        assert_eq!(
            commit_of("Merge pull request #1: x").summary,
            "Merge pull request #1: x",
            "an unparsed subject is kept whole"
        );
    }

    #[test]
    fn an_unknown_type_is_other_but_still_parsed() {
        let commit = commit_of("wip(app): half a window");
        assert_eq!(commit.section, OTHER, "wip is not a known type");
        assert_eq!(commit.scope.as_deref(), Some("app"), "scope still parses");
    }

    #[test]
    fn versions_parse_with_or_without_the_v() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)), "v prefix");
        assert_eq!(parse_version("1.2.3"), Some((1, 2, 3)), "bare");
        assert_eq!(parse_version("v1.2"), None, "two parts");
        assert_eq!(parse_version("v1.2.3.4"), None, "four parts");
        assert_eq!(parse_version("nightly"), None, "not a version");
        assert!(
            parse_version("v0.10.0") > parse_version("v0.9.0"),
            "versions compare numerically, not as text"
        );
    }

    #[test]
    fn the_calendar_conversion_matches_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1), "the epoch");
        assert_eq!(civil_from_days(11_016), (2000, 2, 29), "a leap day");
        assert_eq!(civil_from_days(20_000), (2024, 10, 4), "an arbitrary day");
        assert_eq!(civil_from_days(-1), (1969, 12, 31), "before the epoch");
    }

    #[test]
    fn the_workspace_package_table_is_read_and_nothing_else() -> Result<()> {
        assert_eq!(
            workspace_package_value(MANIFEST, "version").as_deref(),
            Some("0.3.1"),
            "version comes from [workspace.package], not a later table"
        );
        assert_eq!(
            repository_url(MANIFEST)?,
            "https://github.com/lnorton89/strobe",
            "a trailing .git is dropped from the link base"
        );
        assert_eq!(
            workspace_package_value(MANIFEST, "license"),
            None,
            "a missing key is None"
        );
        Ok(())
    }

    #[test]
    fn the_unreleased_section_and_release_dates_are_ignored_by_the_check() {
        let committed = "\
# Changelog

## [Unreleased]

### Added

- something new

## [0.1.0] - 2026-01-01

### Fixed

- a thing

[Unreleased]: https://example.com/compare/v0.1.0...HEAD
[0.1.0]: https://example.com/releases/tag/v0.1.0
";
        let regenerated = committed
            .replace("- something new", "- something else entirely")
            .replace("2026-01-01", "2026-01-02");
        assert_eq!(
            released_only(committed),
            released_only(&regenerated),
            "Unreleased content and heading dates must not matter"
        );
        let drifted = committed.replace("- a thing", "- another thing");
        assert_ne!(
            released_only(committed),
            released_only(&drifted),
            "a released entry that changed must be caught"
        );
    }

    #[test]
    fn unreleased_points_at_the_list_and_the_latest_tag_instead_of_holding_one() {
        let release = Release {
            tag: "v0.1.0".to_owned(),
            version: "0.1.0".to_owned(),
            date: "2026-01-01".to_owned(),
            previous: None,
            withdrawn: Vec::new(),
            commits: vec![commit_of("feat(app): a window")],
        };
        let text = render(&[release], "https://example.com/r");
        assert!(
            text.contains(
                "[every change since v0.1.0](https://example.com/r/compare/v0.1.0...master)"
            ) && text.contains("https://example.com/r/releases?q=nightly"),
            "Unreleased says where the list is, got:\n{text}"
        );
        assert!(
            render(&[], "r").contains("[every change so far](r/commits/master)"),
            "with no release there is nothing to compare with"
        );
        assert!(
            text.contains("[Unreleased]: https://example.com/r/compare/v0.1.0...HEAD"),
            "Unreleased compares against the latest tag"
        );
        assert!(
            text.contains(
                "- **app:** a window ([`0123456`](https://example.com/r/commit/0123456789abcdef))"
            ),
            "an entry carries its scope and commit link, got:\n{text}"
        );
    }

    #[test]
    fn a_withdrawn_tag_is_taken_in_by_the_release_after_it_and_said() -> Result<()> {
        let all =
            parse_withdrawn("# why\n\nv0.7.0 its last test found a fault\nv0.4.0 a bad zip\n")?;
        assert_eq!(
            all.iter().map(|w| w.tag.as_str()).collect::<Vec<_>>(),
            ["v0.4.0", "v0.7.0"],
            "oldest first, comments skipped"
        );
        let taken = withdrawn_between(&all, Some("v0.6.0"), "v0.7.1");
        assert_eq!(taken.len(), 1, "only what lies between the two: {taken:?}");
        assert!(
            withdrawn_between(&all, Some("v0.7.1"), "v0.8.0").is_empty(),
            "the release after that has nothing to say"
        );
        let release = Release {
            tag: "v0.7.1".to_owned(),
            version: "0.7.1".to_owned(),
            date: "2026-12-23".to_owned(),
            previous: Some("v0.6.0".to_owned()),
            withdrawn: taken,
            commits: vec![commit_of("feat: a window")],
        };
        let text = render(&[release], "https://example.com/r");
        assert!(
            text.contains(
                "v0.7.0 was tagged but never published: its last test found a fault. \
                 Its changes are listed here."
            ),
            "the section says it: {text}"
        );
        assert!(
            text.contains("[0.7.1]: https://example.com/r/compare/v0.6.0...v0.7.1"),
            "the link spans both: {text}"
        );
        assert!(
            !text.contains("## [0.7.0]"),
            "no section of its own: {text}"
        );
        for bad in ["v0.7.0", "0.7.0 why", "v0.7 why"] {
            assert!(parse_withdrawn(bad).is_err(), "`{bad}` is refused");
        }
        Ok(())
    }

    #[test]
    fn a_log_keeps_empty_commits_and_drops_changelog_only_ones() {
        let log = format!(
            "{RECORD}a{SEP}feat: empty\n\n\
             {RECORD}b{SEP}docs: changelog\n\nCHANGELOG.md\n\
             {RECORD}c{SEP}fix: both\n\nCHANGELOG.md\nsrc/lib.rs\n"
        );
        let kept: Vec<String> = parse_log(&log).into_iter().map(|(hash, _)| hash).collect();
        assert_eq!(
            kept,
            vec!["a", "c"],
            "an empty commit stays; only a commit of CHANGELOG.md alone goes"
        );
    }

    #[test]
    fn a_trailing_comment_is_not_part_of_a_manifest_value() {
        let manifest =
            "[workspace.package]\nversion = \"1.2.3\" # bump\nlicense = \"MIT # not a comment\"\n";
        assert_eq!(
            workspace_package_value(manifest, "version").as_deref(),
            Some("1.2.3"),
            "the comment after the quotes is cut"
        );
        assert_eq!(
            workspace_package_value(manifest, "license").as_deref(),
            Some("MIT # not a comment"),
            "a # inside quotes is kept"
        );
    }
}

// ============================================================================
// Module:       xtask::release_notes
// Description:  `cargo xtask release-notes`: drafts a release's notes from
//               .github/release-notes-template.md, filling what git knows,
//               and checks that a person finished the rest.
//
// Dependencies: anyhow, clap; crate::changelog (git, releases, commits).
//               No crates beyond what the workspace already pulls in.
// ============================================================================

//! The release body is written, not derived (D997).
//!
//! `CHANGELOG.md` lists every commit and is generated, so it reads like a
//! log. The page people open on GitHub should read like a summary written
//! for the person at the show. This command makes that cheap and makes
//! skipping it impossible:
//!
//! ```sh
//! cargo xtask changelog --release v0.7.0      # as before; commit it
//! cargo xtask release-notes v0.7.0            # drafts docs/release-notes/v0.7.0.md
//! # ... write the prose (a person, or an agent given the drafting material) ...
//! cargo xtask release-notes --check           # what CI runs
//! ```
//!
//! The draft is `.github/release-notes-template.md` with the `{{name}}`
//! slots git can fill (the counts, dates, links, the decisions range, and
//! the changelog section inside a collapsible "Every change") and the prose
//! slots, `{{WRITE}}`, left for a writer. Ahead of the template a comment
//! carries the drafting material: the pull requests since the last tag,
//! grouped by type, and the backlog codes they name, so the writer starts
//! from the facts. `--check` fails while any `{{` is left, while a section
//! is empty, while the drafting material is still in the file, while the
//! checksums marker the release workflow fills is missing, and when "Every
//! change" no longer equals the changelog's section.
//!
//! The notes folder is exempt from the changelog the same way
//! `CHANGELOG.md` is (see `changelog::is_release_paperwork`): the notes
//! embed the changelog section, so a commit of them cannot be in it.

use crate::changelog::{
    self, BREAKING, CHANGELOG, Commit, OTHER, RELEASE_NOTES_DIR, SECTIONS, git,
};
use anyhow::{Context as _, Result, anyhow, bail};
use clap::Args as ClapArgs;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// The template, as shipped in the tree this binary was built from.
const TEMPLATE: &str = include_str!("../../../.github/release-notes-template.md");

/// The slot a writer replaces.
const WRITE: &str = "{{WRITE}}";

/// The line the release workflow's `stage` job replaces with the checksums.
pub(crate) const CHECKSUMS_MARKER: &str = "<!-- STROBE-CHECKSUMS -->";

/// Opens the collapsible section holding the changelog.
const DETAILS_OPEN: &str = "<details>\n<summary>Every change</summary>\n";

/// Closes it.
const DETAILS_CLOSE: &str = "</details>";

/// What the drafting-material comment starts with.
const MATERIAL_MARK: &str = "release-notes drafting material";

/// GitHub refuses a release body over 125000 characters; stay clear of it.
pub(crate) const BODY_LIMIT: usize = 120_000;

/// Sections that must exist, in the template's order. A table section also
/// needs at least one row beyond its header.
const SECTIONS_REQUIRED: &[(&str, bool)] = &[
    ("The headline changes", false),
    ("Upgrading and compatibility", false),
    ("Performing a show", false),
    ("MIDI, audio and tempo", false),
    ("Staying up during a show", false),
    ("Remote control", false),
    ("Performance, with numbers", true),
    ("Scenes, imports and generated controls", false),
    ("Look, feel and accessibility", false),
    ("Website and /play", false),
    ("Build, CI and process", false),
    ("Still in flight and known issues", true),
    ("Download and verify", false),
];

/// Options for `cargo xtask release-notes`.
#[derive(ClapArgs, Debug)]
pub(crate) struct Args {
    /// The release, `vX.Y.Z`. Required to draft; with `--check` it limits
    /// the check to that release's file.
    #[arg(value_name = "vX.Y.Z")]
    tag: Option<String>,
    /// Check the notes (every file in docs/release-notes, and that the
    /// release being cut has one) instead of drafting.
    #[arg(long)]
    check: bool,
    /// Overwrite an existing draft.
    #[arg(long, conflicts_with = "check")]
    force: bool,
}

/// Runs the command.
pub(crate) fn run(args: &Args) -> Result<()> {
    if args.check {
        check_all(args.tag.as_deref())
    } else {
        let tag = args.tag.as_deref().ok_or_else(|| {
            anyhow!("name the release to draft: cargo xtask release-notes v0.7.0")
        })?;
        draft(tag, args.force)
    }
}

/// The notes file for a tag.
fn notes_path(tag: &str) -> PathBuf {
    Path::new(RELEASE_NOTES_DIR).join(format!("{tag}.md"))
}

/// `vX.Y.Z` with three numbers, and nothing else.
fn valid_tag(tag: &str) -> bool {
    let Some(rest) = tag.strip_prefix('v') else {
        return false;
    };
    let parts: Vec<&str> = rest.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// What git and the changelog say about the release being cut.
struct Facts {
    tag: String,
    previous: Option<String>,
    date: String,
    repo: String,
    commits: Vec<Commit>,
    /// How many pull requests were merged in the range.
    pull_requests: usize,
    /// Added decisions' numbers, in the range.
    decisions: Vec<u32>,
    /// The people who wrote it, with their commit counts, most first.
    contributors: Vec<(String, usize)>,
    /// The changelog's section for the release.
    changelog: String,
}

/// Drafts the notes for `tag` into docs/release-notes.
fn draft(tag: &str, force: bool) -> Result<()> {
    if !valid_tag(tag) {
        bail!("`{tag}` is not a release; expected something like v0.7.0");
    }
    let path = notes_path(tag);
    if path.exists() && !force {
        bail!(
            "{} already exists; edit it, or pass --force to start again",
            path.display()
        );
    }
    let facts = gather(tag)?;
    let text = render_draft(TEMPLATE, &facts)?;
    fs::create_dir_all(RELEASE_NOTES_DIR)
        .with_context(|| format!("could not create {RELEASE_NOTES_DIR}"))?;
    fs::write(&path, text).with_context(|| format!("could not write {}", path.display()))?;
    println!(
        "Drafted {}: {} commits, {} pull requests.\n\
         Write each {{{{WRITE}}}} (the guidance is in the comments), delete the drafting-material \
         comment at the top, then run `cargo xtask release-notes --check`.",
        path.display(),
        facts.commits.len(),
        facts.pull_requests
    );
    Ok(())
}

/// Reads git and the changelog for `tag`.
fn gather(tag: &str) -> Result<Facts> {
    let manifest = fs::read_to_string("Cargo.toml").context("failed to read Cargo.toml")?;
    let repo = changelog::repository_url(&manifest)?;
    let version = tag.trim_start_matches('v');
    let text = fs::read_to_string(CHANGELOG).with_context(|| {
        format!("{CHANGELOG} is missing; run `cargo xtask changelog --release {tag}`")
    })?;
    let Some(section) = changelog_section(&text, version) else {
        bail!(
            "{CHANGELOG} has no [{version}] section; run `cargo xtask changelog --release {tag}` \
             and commit it first"
        );
    };
    let previous = changelog::releases()?.first().map(|r| r.tag.clone());
    let range = match &previous {
        Some(prev) => format!("{prev}..HEAD"),
        None => "HEAD".to_owned(),
    };
    let added = git(&[
        "diff",
        "--name-only",
        "--diff-filter=A",
        &range,
        "--",
        "docs/decisions",
    ])
    .unwrap_or_default();
    let shortlog = git(&["shortlog", "-sn", "--no-merges", &range])?;
    let merges = git(&["log", "--merges", "--format=%s", &range])?;
    let commits = changelog::commits(&range)?;
    Ok(Facts {
        tag: tag.to_owned(),
        date: changelog::utc_date(std::time::SystemTime::now()),
        pull_requests: merged_pull_requests(&commits, &merges),
        commits,
        decisions: decision_numbers(&added),
        contributors: people(parse_shortlog(&shortlog)),
        changelog: section,
        previous,
        repo,
    })
}

/// Contributors without the bots: GitHub ends an app's name in `[bot]`, and
/// a dependency bump is not somebody's contribution.
fn people(mut authors: Vec<(String, usize)>) -> Vec<(String, usize)> {
    authors.retain(|(name, _)| !name.ends_with("[bot]"));
    authors
}

/// The numbers of the decision files in a `git diff --name-only` listing.
fn decision_numbers(listing: &str) -> Vec<u32> {
    let mut numbers: Vec<u32> = listing
        .lines()
        .filter_map(|line| {
            let name = line.trim().strip_prefix("docs/decisions/D")?;
            name.strip_suffix(".md")?.parse().ok()
        })
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers
}

/// `git shortlog -sn` lines (`   12\tName`) as (name, count).
fn parse_shortlog(text: &str) -> Vec<(String, usize)> {
    text.lines()
        .filter_map(|line| {
            let (count, name) = line.trim().split_once('\t')?;
            Some((name.trim().to_owned(), count.trim().parse().ok()?))
        })
        .collect()
}

/// How many pull requests a range merged: a squash names its number in the
/// commit's subject and a merge commit in its own, which the changelog does
/// not list. A number both name is one pull request.
fn merged_pull_requests(commits: &[Commit], merges: &str) -> usize {
    let squashed = commits.iter().filter_map(|c| pr_number(&c.summary));
    let merged = merges
        .lines()
        .filter_map(|subject| github_merge_number(subject).or_else(|| pr_number(subject)));
    squashed.chain(merged).collect::<BTreeSet<u64>>().len()
}

/// The number in GitHub's own merge subject, `Merge pull request #12 from x`.
fn github_merge_number(subject: &str) -> Option<u64> {
    let rest = subject.strip_prefix("Merge pull request #")?;
    rest.split(' ').next()?.parse().ok()
}

/// The pull request a squash-merged subject names, from its trailing
/// `(#123)`.
fn pr_number(summary: &str) -> Option<u64> {
    let at = summary.rfind("(#")?;
    let digits: String = summary
        .get(at + 2..)?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let rest = summary.get(at + 2 + digits.len()..)?;
    if digits.is_empty() || rest.trim() != ")" {
        return None;
    }
    digits.parse().ok()
}

/// The subject without the trailing `(#123)` that `pr_number` reads.
fn without_pr_number(summary: &str) -> &str {
    match (pr_number(summary), summary.rfind("(#")) {
        (Some(_), Some(at)) => summary.get(..at).unwrap_or(summary).trim_end(),
        _ => summary,
    }
}

/// Backlog codes (`U-32`, `R-07`) named in text, in order, once each.
fn backlog_codes(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut found: Vec<String> = Vec::new();
    for at in 0..bytes.len() {
        let Some(&[letter, b'-', d1, d2]) = bytes.get(at..at + 4) else {
            continue;
        };
        let before_ok = at == 0 || !bytes[at - 1].is_ascii_alphanumeric();
        let after_ok = bytes.get(at + 4).is_none_or(|b| !b.is_ascii_alphanumeric());
        if before_ok
            && after_ok
            && letter.is_ascii_uppercase()
            && d1.is_ascii_digit()
            && d2.is_ascii_digit()
        {
            let code = format!("{}-{}{}", letter as char, d1 as char, d2 as char);
            if !found.contains(&code) {
                found.push(code);
            }
        }
    }
    found
}

/// `D859 to D995`, `D995`, or `none`.
fn decisions_range(numbers: &[u32]) -> String {
    match (numbers.first(), numbers.last()) {
        (Some(a), Some(b)) if a == b => format!("D{a}"),
        (Some(a), Some(b)) => format!("D{a} to D{b}"),
        _ => "none".to_owned(),
    }
}

/// The section for `version` in the changelog's text, without its heading:
/// to the next `## ` heading or the link references at the end.
fn changelog_section(text: &str, version: &str) -> Option<String> {
    let heading = format!("## [{version}]");
    let mut on = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if !on {
            on = line.starts_with(&heading);
            continue;
        }
        if line.starts_with("## ") || is_link_reference(line) {
            break;
        }
        out.push(line);
    }
    let body = out.join("\n").trim().to_owned();
    (on && !body.is_empty()).then_some(body)
}

/// A changelog link-reference line, `[0.6.0]: https://...`.
fn is_link_reference(line: &str) -> bool {
    line.starts_with('[') && line.contains("]: ")
}

/// The drafting material: pull requests by type and the backlog codes.
fn material(commits: &[Commit]) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "<!-- {MATERIAL_MARK}: delete this block before committing."
    );
    let prs = commits
        .iter()
        .filter(|c| pr_number(&c.summary).is_some())
        .count();
    let _ = writeln!(
        out,
        "{} commits, {prs} with a pull request number. Write from these; do not paste them.\n",
        commits.len()
    );
    let headings = std::iter::once(BREAKING)
        .chain(SECTIONS.iter().map(|(heading, _)| *heading))
        .chain(std::iter::once(OTHER));
    let mut codes: Vec<String> = Vec::new();
    for heading in headings {
        let group: Vec<&Commit> = commits.iter().filter(|c| c.section == heading).collect();
        if group.is_empty() {
            continue;
        }
        let _ = writeln!(out, "{heading} ({}):", group.len());
        for commit in group {
            let reference = pr_number(&commit.summary)
                .map_or_else(|| commit.short.clone(), |number| format!("#{number}"));
            let scope = commit
                .scope
                .as_deref()
                .map_or_else(String::new, |s| format!("{s}: "));
            // The number already leads the line. A comment ends at the first `-->`.
            let summary =
                format!("{scope}{}", without_pr_number(&commit.summary)).replace("-->", "--&gt;");
            let _ = writeln!(out, "- {reference} {summary}");
            for code in backlog_codes(&commit.summary) {
                if !codes.contains(&code) {
                    codes.push(code);
                }
            }
        }
        out.push('\n');
    }
    codes.sort();
    let _ = writeln!(
        out,
        "Backlog items named ({}): {}",
        codes.len(),
        codes.join(", ")
    );
    out.push_str("-->\n\n");
    out
}

/// Replaces `f` over the text outside HTML comments; comments pass through.
fn outside_comments(text: &str, mut f: impl FnMut(&str) -> String) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&f(&rest[..start]));
        let tail = &rest[start..];
        let end = tail.find("-->").map_or(tail.len(), |at| at + 3);
        out.push_str(&tail[..end]);
        rest = &tail[end..];
    }
    out.push_str(&f(rest));
    out
}

/// The template with the slots git can fill, filled.
fn render_draft(template: &str, facts: &Facts) -> Result<String> {
    let repo_slug = facts
        .repo
        .strip_prefix("https://github.com/")
        .unwrap_or(&facts.repo);
    let compare_url = match &facts.previous {
        Some(prev) => format!("{}/compare/{prev}...{}", facts.repo, facts.tag),
        None => format!("{}/commits/{}", facts.repo, facts.tag),
    };
    let contributors = facts.contributors.len();
    let slots: [(&str, String); 11] = [
        ("tag", facts.tag.clone()),
        (
            "previous",
            facts
                .previous
                .clone()
                .unwrap_or_else(|| "the start of the project".to_owned()),
        ),
        ("date", facts.date.clone()),
        ("repo_slug", repo_slug.to_owned()),
        ("compare_url", compare_url),
        ("pull_requests", facts.pull_requests.to_string()),
        ("commits", facts.commits.len().to_string()),
        ("decisions_count", facts.decisions.len().to_string()),
        ("decisions_range", decisions_range(&facts.decisions)),
        ("contributors_count", contributors.to_string()),
        (
            "contributors_word",
            if contributors == 1 {
                "contributor"
            } else {
                "contributors"
            }
            .to_owned(),
        ),
    ];
    let mut unknown: Vec<String> = Vec::new();
    let filled = outside_comments(template, |chunk| {
        let mut chunk = chunk.to_owned();
        for (name, value) in &slots {
            chunk = chunk.replace(&format!("{{{{{name}}}}}"), value);
        }
        // `{{changelog}}` is filled last, below: its text is not scanned.
        let mut scan = chunk.replace(WRITE, "").replace("{{changelog}}", "");
        while let Some(at) = scan.find("{{") {
            let end = scan[at..].find("}}").map_or(scan.len(), |e| at + e + 2);
            unknown.push(scan[at..end].to_owned());
            scan = scan[end..].to_owned();
        }
        chunk
    });
    if let Some(slot) = unknown.first() {
        bail!("the template has a slot this command does not know: {slot}");
    }
    let body = filled.replace("{{changelog}}", &facts.changelog);
    Ok(format!("{}{body}", material(&facts.commits)))
}

/// Everything `--check` finds wrong with a release's notes. `section` is the
/// changelog's text for the release, when it is known.
fn problems(text: &str, tag: &str, section: Option<&str>) -> Vec<String> {
    let mut found = Vec::new();
    if text.contains(MATERIAL_MARK) {
        found.push(
            "the drafting-material comment is still at the top; delete it once the notes are written"
                .to_owned(),
        );
    }
    if !text.contains(CHECKSUMS_MARKER) {
        found.push(format!(
            "the `{CHECKSUMS_MARKER}` line is missing; the release workflow fills the file hashes there"
        ));
    }
    if text.chars().count() > BODY_LIMIT {
        found.push(format!(
            "the notes are over {BODY_LIMIT} characters; GitHub refuses a release body past 125000"
        ));
    }
    let Some((before, after)) = text.split_once(DETAILS_OPEN) else {
        found.push("the collapsible \"Every change\" section is missing".to_owned());
        return found;
    };
    match after.rsplit_once(DETAILS_CLOSE) {
        None => found.push("the \"Every change\" section is never closed".to_owned()),
        Some((inside, _)) => {
            if let Some(expected) = section
                && inside.trim() != expected.trim()
            {
                found.push(format!(
                    "\"Every change\" is not CHANGELOG.md's [{}] section any more; \
                     regenerate with `cargo xtask release-notes {tag} --force` and write the prose again, \
                     or paste the section in",
                    tag.trim_start_matches('v')
                ));
            }
        }
    }
    let visible = strip_comments(before);
    found.extend(section_problems(&visible, tag));
    found
}

/// The text without its HTML comments.
fn strip_comments(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        rest = tail.find("-->").map_or("", |at| &tail[at + 3..]);
    }
    out.push_str(rest);
    out
}

/// Problems in the visible text above "Every change": leftover slots, a wrong
/// title, missing or empty sections, tables with no rows.
fn section_problems(visible: &str, tag: &str) -> Vec<String> {
    let mut found = Vec::new();
    let title = format!("# Strobe {tag}");
    if !visible.lines().any(|l| l.trim_end() == title) {
        found.push(format!(
            "the title line `{title}` is missing or names another release"
        ));
    }
    // (heading, body lines) in order; the first entry is the cover.
    let mut sections: Vec<(String, Vec<&str>)> = vec![("the title block".to_owned(), Vec::new())];
    for line in visible.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            sections.push((heading.trim().to_owned(), Vec::new()));
        } else if let Some((_, body)) = sections.last_mut() {
            body.push(line);
        }
    }
    for (heading, body) in &sections {
        for line in body {
            if line.contains(WRITE) {
                found.push(format!("{heading}: still to write ({WRITE})"));
            } else if let Some(at) = line.find("{{") {
                let slot = line[at..].split("}}").next().unwrap_or("{{");
                found.push(format!("{heading}: an unfilled slot, `{slot}}}}}`"));
            }
        }
    }
    for (required, table) in SECTIONS_REQUIRED {
        let Some((_, body)) = sections.iter().find(|(h, _)| h == required) else {
            found.push(format!("the section `## {required}` is missing"));
            continue;
        };
        if body.iter().all(|l| l.trim().is_empty()) {
            found.push(format!(
                "{required}: empty; write \"Nothing this release.\" if that is the truth"
            ));
        } else if *table
            && body
                .iter()
                .filter(|l| l.trim_start().starts_with('|'))
                .count()
                < 3
        {
            found.push(format!("{required}: the table has no rows"));
        }
    }
    found
}

/// Checks one notes file.
fn check_file(path: &Path, tag: &str, changelog_text: &str) -> Result<Vec<String>> {
    let text =
        fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;
    let section = changelog_section(changelog_text, tag.trim_start_matches('v'));
    let mut found = problems(&text, tag, section.as_deref());
    if section.is_none() {
        found.push(format!(
            "{CHANGELOG} has no [{}] section",
            tag.trim_start_matches('v')
        ));
    }
    Ok(found)
}

/// `--check`: one release's file, or every file plus the release being cut.
pub(crate) fn check_all(tag: Option<&str>) -> Result<()> {
    let changelog_text = fs::read_to_string(CHANGELOG).unwrap_or_default();
    let mut tags: BTreeSet<String> = BTreeSet::new();
    match tag {
        Some(tag) => {
            if !valid_tag(tag) {
                bail!("`{tag}` is not a release; expected something like v0.7.0");
            }
            tags.insert(tag.to_owned());
        }
        None => {
            if let Ok(entries) = fs::read_dir(RELEASE_NOTES_DIR) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if let Some(stem) = name.strip_suffix(".md")
                        && valid_tag(stem)
                    {
                        tags.insert(stem.to_owned());
                    }
                }
            }
            // The release being cut (a leading changelog section whose tag
            // does not exist yet) must have notes before it can be tagged.
            let releases = changelog::releases()?;
            if let Some(version) = changelog::pending_version(&changelog_text, &releases) {
                tags.insert(format!("v{version}"));
            }
        }
    }
    let mut failures = Vec::new();
    for tag in &tags {
        let path = notes_path(tag);
        if !path.is_file() {
            failures.push(format!(
                "{}: missing; draft it with `cargo xtask release-notes {tag}`",
                path.display()
            ));
            continue;
        }
        for problem in check_file(&path, tag, &changelog_text)? {
            failures.push(format!("{}: {problem}", path.display()));
        }
    }
    if failures.is_empty() {
        println!(
            "release notes: {} file(s) checked, all finished.",
            tags.len()
        );
        Ok(())
    } else {
        bail!(
            "release notes are not finished:\n  {}",
            failures.join("\n  ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(summary: &str, section: &'static str) -> Commit {
        Commit {
            hash: "0123456789abcdef".to_owned(),
            short: "0123456".to_owned(),
            section,
            scope: None,
            summary: summary.to_owned(),
        }
    }

    fn facts() -> Facts {
        Facts {
            tag: "v0.7.0".to_owned(),
            previous: Some("v0.6.0".to_owned()),
            date: "2026-12-20".to_owned(),
            repo: "https://github.com/lnorton89/strobe".to_owned(),
            commits: vec![
                commit("a second deck (U-32, U-33) (#282)", "Added"),
                commit("a crash fix --> in a comment (R-11) (#253)", "Fixed"),
                commit("no pull request number here", "Fixed"),
            ],
            pull_requests: 2,
            decisions: vec![859, 860, 995],
            contributors: vec![("Lawrence".to_owned(), 3)],
            changelog: "### Added\n\n- a thing ([abc1234](x))".to_owned(),
        }
    }

    /// The shipped template, drafted, with every prose slot written.
    fn finished() -> Result<String> {
        let draft = render_draft(TEMPLATE, &facts())?;
        let (_, body) = draft
            .split_once("-->\n\n")
            .ok_or_else(|| anyhow!("the draft has no drafting material to cut"))?;
        let mut text = body.to_owned();
        // The table slots need real rows; the rest take a sentence.
        text = text.replace("| What | Machine | Before | After |\n|---|---|---:|---:|\n{{WRITE}}",
            "| What | Machine | Before | After |\n|---|---|---:|---:|\n| Scene 19 | T480 | 27 ms | 15 ms |");
        text = text.replace(
            "| Item | State |\n|---|---|\n{{WRITE}}",
            "| Item | State |\n|---|---|\n| GPU reset (R-07) | Fixed on the RX 580 |",
        );
        Ok(outside_comments(&text, |chunk| {
            chunk.replace(WRITE, "Written.")
        }))
    }

    #[test]
    fn the_template_drafts_with_every_slot_known() -> Result<()> {
        let draft = render_draft(TEMPLATE, &facts())?;
        assert!(draft.contains("# Strobe v0.7.0"), "the tag fills the title");
        assert!(
            draft.contains("| **2** | **3** | **3** | **1** |"),
            "the cover counts: 2 pull requests, 3 commits, 3 decisions, 1 contributor: {draft}"
        );
        assert!(
            draft.contains("D859 to D995"),
            "the decisions range fills the cover"
        );
        assert!(
            draft.contains("/compare/v0.6.0...v0.7.0"),
            "the compare link names both tags"
        );
        assert!(
            draft.contains(
                "gh attestation verify strobe-v0.7.0-x86_64-pc-windows-msvc.zip -R lnorton89/strobe"
            ),
            "the verify command names the file and the repository"
        );
        assert!(
            draft.contains("- a thing ([abc1234](x))"),
            "the changelog section is inside Every change"
        );
        Ok(())
    }

    #[test]
    fn the_drafting_material_groups_pull_requests_and_lists_codes() -> Result<()> {
        let draft = render_draft(TEMPLATE, &facts())?;
        assert!(
            draft.starts_with("<!-- release-notes drafting material"),
            "the material leads the file"
        );
        assert!(
            draft.contains("Added (1):\n- #282 a second deck"),
            "an added commit is listed under Added with its PR number: {draft}"
        );
        assert!(
            draft.contains("- #253 a crash fix --&gt; in a comment"),
            "a `-->` in a subject cannot end the comment"
        );
        assert!(
            draft.contains("- 0123456 no pull request number here"),
            "a commit with no PR is named by its hash"
        );
        assert!(
            draft.contains("Backlog items named (3): R-11, U-32, U-33"),
            "the codes are collected once each, sorted"
        );
        Ok(())
    }

    #[test]
    fn a_fresh_draft_fails_the_check_and_a_finished_one_passes() -> Result<()> {
        let draft = render_draft(TEMPLATE, &facts())?;
        let found = problems(&draft, "v0.7.0", Some(&facts().changelog));
        assert!(
            found.iter().any(|p| p.contains("drafting-material")),
            "the leftover material is named: {found:?}"
        );
        assert!(
            found
                .iter()
                .any(|p| p.contains("The headline changes: still to write")),
            "an unwritten section is named by heading: {found:?}"
        );
        let text = finished()?;
        let found = problems(&text, "v0.7.0", Some(&facts().changelog));
        assert!(
            found.is_empty(),
            "a finished file has no problems: {found:?}"
        );
        Ok(())
    }

    /// `text` with the body of one section cut out.
    fn emptied(text: &str, heading: &str, next: &str) -> String {
        let (from, to) = (format!("## {heading}"), format!("## {next}"));
        match (text.find(&from), text.find(&to)) {
            (Some(a), Some(b)) if a < b => {
                format!("{}{from}\n\n{}", &text[..a], &text[b..])
            }
            _ => text.to_owned(),
        }
    }

    #[test]
    fn the_check_names_each_way_a_file_can_be_wrong() -> Result<()> {
        let good = finished()?;
        let cases: [(String, &str); 7] = [
            (
                good.replace("# Strobe v0.7.0", "# Strobe v0.6.9"),
                "names another release",
            ),
            (good.replace(CHECKSUMS_MARKER, ""), "hashes"),
            (
                emptied(&good, "Remote control", "Performance, with numbers"),
                "Remote control: empty",
            ),
            (
                good.replace("## Website and /play", "## Web"),
                "`## Website and /play` is missing",
            ),
            (
                good.replace("| Scene 19 | T480 | 27 ms | 15 ms |\n", ""),
                "the table has no rows",
            ),
            (
                good.replace("- a thing", "- another thing"),
                "not CHANGELOG.md's",
            ),
            (good.replace("Written.", "{{oops}}"), "an unfilled slot"),
        ];
        for (text, wanted) in cases {
            let found = problems(&text, "v0.7.0", Some(&facts().changelog));
            assert!(
                found.iter().any(|p| p.contains(wanted)),
                "expected a problem containing `{wanted}`, got {found:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn slots_inside_comments_are_guidance_not_leftovers() -> Result<()> {
        let text = finished()?;
        assert!(
            text.contains("<!--") && text.contains(WRITE),
            "the finished file keeps its guidance comments"
        );
        let found = problems(&text, "v0.7.0", Some(&facts().changelog));
        assert!(
            found.is_empty(),
            "guidance comments mentioning slots pass: {found:?}"
        );
        Ok(())
    }

    #[test]
    fn an_unknown_slot_in_the_template_is_an_error() {
        let result = render_draft("# Strobe {{tag}}\n{{nonsense}}\n", &facts());
        assert!(
            result.is_err(),
            "a slot nobody fills must not ship in a draft"
        );
    }

    #[test]
    fn pull_request_numbers_come_from_the_trailing_reference() {
        assert_eq!(pr_number("a (G-10) fix (#299)"), Some(299), "the last (#n)");
        assert_eq!(pr_number("no number"), None, "none");
        assert_eq!(pr_number("mentions (#12) midway"), None, "not trailing");
        assert_eq!(
            without_pr_number("a (G-10) fix (#299)"),
            "a (G-10) fix",
            "only the trailing number goes"
        );
        assert_eq!(
            without_pr_number("mentions (#12) midway"),
            "mentions (#12) midway",
            "a number inside the subject stays"
        );
        assert_eq!(pr_number("empty (#)"), None, "no digits");
    }

    #[test]
    fn a_pull_request_merged_with_a_merge_commit_counts_and_each_counts_once() {
        let commits = [
            commit("a second deck (#282)", "Added"),
            commit("a part of a merged branch", "Fixed"),
            commit("another part, named already (#430)", "Fixed"),
        ];
        let merges = "Merge the release review's fixes (#430)\n\
                      Merge pull request #211 from lnorton89/release/v0.6.0\n\
                      Merge remote-tracking branch 'origin/master' into fix/x\n";
        assert_eq!(
            merged_pull_requests(&commits, merges),
            3,
            "282, 430 once and 211; a branch brought up to date is none"
        );
        assert_eq!(merged_pull_requests(&[], ""), 0, "nothing merged");
    }

    #[test]
    fn backlog_codes_need_a_boundary_and_two_digits() {
        assert_eq!(
            backlog_codes("feat: x (U-13, R-06, I-05) and U-32 to U-34"),
            ["U-13", "R-06", "I-05", "U-32", "U-34"],
            "codes in a list and in prose, once each"
        );
        assert!(
            backlog_codes("UTF-16 and SHA-256 and x86-64 and A-123").is_empty(),
            "words that merely look like codes are not codes"
        );
    }

    #[test]
    fn decisions_are_read_from_added_files_and_ranged() {
        let listing = "docs/decisions/D995.md\ndocs/decisions/D859.md\ndocs/decisions/README.md\n";
        let numbers = decision_numbers(listing);
        assert_eq!(numbers, [859, 995], "sorted, only D<n>.md");
        assert_eq!(decisions_range(&numbers), "D859 to D995", "a range");
        assert_eq!(decisions_range(&[7]), "D7", "one decision");
        assert_eq!(decisions_range(&[]), "none", "none");
    }

    #[test]
    fn shortlog_lines_become_names_and_counts() {
        assert_eq!(
            parse_shortlog("    90\tLawrence\n     2\tSomeone Else\n"),
            [("Lawrence".to_owned(), 90), ("Someone Else".to_owned(), 2)],
            "count then tab then name"
        );
    }

    #[test]
    fn a_bot_is_no_contributor_and_one_person_is_singular() -> Result<()> {
        let mut facts = facts();
        facts.contributors = people(parse_shortlog(
            "    90\tLawrence\n     8\tdependabot[bot]\n",
        ));
        assert_eq!(
            facts.contributors,
            [("Lawrence".to_owned(), 90)],
            "the bot is left out"
        );
        let one = render_draft(TEMPLATE, &facts)?;
        assert!(one.contains("| **1** |"), "one is counted: {one}");
        assert!(one.contains("| contributor |"), "one is singular: {one}");

        facts.contributors.push(("Someone Else".to_owned(), 2));
        let two = render_draft(TEMPLATE, &facts)?;
        assert!(two.contains("| contributors |"), "two are plural: {two}");
        Ok(())
    }

    #[test]
    fn a_changelog_section_stops_at_the_next_heading_or_the_links() {
        let text = "# Changelog\n\n## [Unreleased]\n\n### Added\n- u\n\n## [0.7.0] - 2026-12-20\n\n### Added\n- a\n\n## [0.6.0] - 2026-12-10\n\n- b\n\n[Unreleased]: https://x\n[0.7.0]: https://y\n";
        assert_eq!(
            changelog_section(text, "0.7.0").as_deref(),
            Some("### Added\n- a"),
            "the section between its heading and the next"
        );
        assert_eq!(
            changelog_section(text, "0.6.0").as_deref(),
            Some("- b"),
            "the last section stops at the link references"
        );
        assert_eq!(changelog_section(text, "0.5.0"), None, "no such section");
    }

    #[test]
    fn tags_are_three_numbers_after_a_v() {
        assert!(valid_tag("v0.7.0"), "a plain tag");
        assert!(!valid_tag("0.7.0"), "no v");
        assert!(!valid_tag("v0.7"), "two parts");
        assert!(!valid_tag("v0.7.0-rc1"), "no suffix");
    }

    #[test]
    fn the_notes_folder_is_release_paperwork_like_the_changelog() {
        assert!(
            changelog_paperwork("docs/release-notes/v0.7.0.md"),
            "a notes file"
        );
        assert!(changelog_paperwork("CHANGELOG.md"), "the changelog");
        assert!(
            !changelog_paperwork("docs/release-notes-template.md"),
            "a sibling that merely shares the prefix"
        );
    }

    fn changelog_paperwork(path: &str) -> bool {
        changelog::is_release_paperwork(path)
    }
}

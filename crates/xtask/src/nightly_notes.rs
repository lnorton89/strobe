// ============================================================================
// Module:       xtask::nightly_notes
// Description:  `cargo xtask nightly-notes`: a nightly build's release body,
//               from the git history alone: what changed since the nightly
//               before it and since the last release.
//
// Dependencies: anyhow, clap; crate::changelog (git, commits, sections),
//               crate::release_notes (the checksums marker, the size limit)
// ============================================================================

//! What a nightly build changed (D1370).
//!
//! A release's notes are written by a person (D997). A nightly has no
//! writer, so its notes answer one question, "what is different from the
//! one I have?", from the commit subjects:
//!
//! ```sh
//! cargo xtask nightly-notes --from v0.7.1            # print them, for HEAD
//! cargo xtask nightly-notes --from <rev> --to <rev> --tag nightly-20261227-b2d247a2 --out notes.md
//! ```
//!
//! The changes since the nightly before (`--from`) come first, by type as in
//! `CHANGELOG.md`, each with its pull request and its commit. Documentation,
//! CI and tests are folded, because nobody downloads a build for them. The
//! whole list since the last release (`--stable`, the newest version tag
//! unless named) is folded below.
//!
//! The comparison links name commits, not nightly tags: old nightlies are
//! deleted with their tags, and a commit on `master` stays.

use crate::changelog::{self, Commit, git};
use crate::release_notes::{BODY_LIMIT, CHECKSUMS_MARKER};
use anyhow::{Context as _, Result, anyhow, bail};
use clap::Args as ClapArgs;
use std::fs;
use std::path::{Path, PathBuf};

/// What a nightly's tag starts with. Not `v`: the release workflow, the
/// changelog and the website all take a `v` tag for a release.
const TAG_PREFIX: &str = "nightly-";

/// Characters of the commit's hash in a nightly's tag.
const TAG_HASH: usize = 8;

/// The changelog headings whose changes reach no user, folded.
const BEHIND_THE_SCENES: [&str; 3] = ["Documentation", "Internal", "Tests"];

/// Options for `cargo xtask nightly-notes`.
#[derive(ClapArgs, Debug)]
pub(crate) struct Args {
    /// The commit the build before this one was made from. Without it the
    /// notes list everything since the last release.
    #[arg(long, value_name = "REV")]
    from: Option<String>,
    /// The commit this build is made from.
    #[arg(long, value_name = "REV", default_value = "HEAD")]
    to: String,
    /// The last release; the newest version tag when not named.
    #[arg(long, value_name = "vX.Y.Z")]
    stable: Option<String>,
    /// The build's own tag; today's date and the commit when not named.
    #[arg(long, value_name = "nightly-YYYYMMDD-HASH")]
    tag: Option<String>,
    /// Write the notes to this file instead of printing them.
    #[arg(long, value_name = "FILE")]
    out: Option<PathBuf>,
}

impl Args {
    /// The same options with `--out` taken from where it was typed.
    pub(crate) fn anchored(self, invoked_from: &Path) -> Self {
        Self {
            out: self.out.map(|path| invoked_from.join(path)),
            ..self
        }
    }
}

/// A range of history: where it starts and what landed in it.
struct Since {
    /// Full hash of the commit the range starts after.
    hash: String,
    commits: Vec<Commit>,
}

/// Everything the notes are made from.
struct Facts {
    tag: String,
    /// Full hash of the commit built.
    hash: String,
    repo: String,
    stable_tag: String,
    /// Since the build before, when there was one.
    nightly: Option<Since>,
    stable: Since,
}

/// Runs the command.
pub(crate) fn run(args: &Args) -> Result<()> {
    let text = render(&gather(args)?);
    match &args.out {
        Some(path) => {
            fs::write(path, text).with_context(|| format!("could not write {}", path.display()))?;
            println!("wrote {}", path.display());
        }
        None => print!("{text}"),
    }
    Ok(())
}

/// Reads git for the range the options name.
fn gather(args: &Args) -> Result<Facts> {
    let manifest = fs::read_to_string("Cargo.toml").context("failed to read Cargo.toml")?;
    let repo = changelog::repository_url(&manifest)?;
    let hash = resolve(&args.to)?;
    let stable_tag = match &args.stable {
        Some(tag) => tag.clone(),
        None => changelog::releases()?
            .first()
            .map(|release| release.tag.clone())
            .ok_or_else(|| anyhow!("no release tag here; `git fetch --tags`, or name --stable"))?,
    };
    let tag = match &args.tag {
        Some(tag) => tag.clone(),
        None => {
            let today = changelog::utc_date(std::time::SystemTime::now()).replace('-', "");
            format!("{TAG_PREFIX}{today}-{}", short(&hash))
        }
    };
    if !names(&tag, &hash) {
        bail!(
            "`{tag}` is not this build's tag; expected {TAG_PREFIX}YYYYMMDD-{}",
            short(&hash)
        );
    }
    Ok(Facts {
        nightly: args
            .from
            .as_deref()
            .map(|from| since(from, &hash))
            .transpose()?,
        stable: since(&stable_tag, &hash)?,
        tag,
        hash,
        repo,
        stable_tag,
    })
}

/// The full hash of the commit `rev` names.
fn resolve(rev: &str) -> Result<String> {
    let hash = git(&["rev-parse", "--verify", &format!("{rev}^{{commit}}")])
        .with_context(|| format!("`{rev}` is no commit in this checkout"))?;
    Ok(hash.trim().to_owned())
}

/// What landed after `from`, up to `to`. `from` has to be behind `to`:
/// otherwise the list would leave out what the older build has and this one
/// does not.
fn since(from: &str, to: &str) -> Result<Since> {
    let hash = resolve(from)?;
    git(&["merge-base", "--is-ancestor", &hash, to])
        .with_context(|| format!("{from} is not in the history of {to}"))?;
    let commits = changelog::commits(&format!("{hash}..{to}"))?;
    Ok(Since { hash, commits })
}

/// The part of a hash a nightly's tag carries.
fn short(hash: &str) -> &str {
    hash.get(..TAG_HASH).unwrap_or(hash)
}

/// Whether `tag` is `nightly-YYYYMMDD-HASH` for the commit `hash`.
fn names(tag: &str, hash: &str) -> bool {
    tag.strip_prefix(TAG_PREFIX)
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(date, commit)| {
            date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) && commit == short(hash)
        })
}

/// `nightly-20261227-b2d247a2`'s date, `2026-12-27`.
fn date(tag: &str) -> Option<String> {
    let digits = tag.strip_prefix(TAG_PREFIX)?.split('-').next()?;
    Some(format!(
        "{}-{}-{}",
        digits.get(..4)?,
        digits.get(4..6)?,
        digits.get(6..8)?
    ))
}

/// The notes, with the list since the release left to its link when the
/// whole would be more than GitHub takes.
fn render(facts: &Facts) -> String {
    let whole = body(facts, true);
    if whole.chars().count() <= BODY_LIMIT {
        whole
    } else {
        body(facts, false)
    }
}

/// The notes' text. `everything` includes the list since the release.
fn body(facts: &Facts, everything: bool) -> String {
    let Facts {
        tag,
        hash,
        repo,
        stable_tag,
        nightly,
        stable,
    } = facts;
    let mut out = format!(
        "# Strobe nightly {}\n\n\
         Built from `master` at [`{}`]({repo}/commit/{hash}) after its automatic tests passed. \
         Nobody has tried it on a real machine: for a show, use \
         [{stable_tag}]({repo}/releases/tag/{stable_tag}). It reads and saves the same settings \
         as the release.\n\n",
        date(tag).unwrap_or_else(|| tag.clone()),
        short(hash),
    );
    if let Some(nightly) = nightly {
        out.push_str(&format!(
            "- Since the last nightly: {}\n",
            count(nightly, hash, repo)
        ));
    }
    out.push_str(&format!(
        "- Since {stable_tag}: {}\n",
        count(stable, hash, repo)
    ));

    match nightly {
        Some(nightly) => {
            out.push_str("\n## Since the last nightly\n");
            push_changes(&mut out, &nightly.commits, repo);
            if everything && !stable.commits.is_empty() {
                out.push_str(&format!(
                    "\n<details>\n<summary>Everything since {stable_tag}</summary>\n"
                ));
                push_list(&mut out, stable.commits.iter(), repo);
                out.push_str("\n</details>\n");
            }
        }
        None => {
            out.push_str(&format!("\n## Since {stable_tag}\n"));
            push_changes(&mut out, &stable.commits, repo);
        }
    }

    out.push_str(&format!(
        "\n## Download\n\n\
         `strobe-{tag}-x86_64-pc-windows-msvc.zip` is the program for 64-bit Windows. Unpack it \
         into a folder of its own. The `-symbols` zip is only for reading a crash report. \
         Neither is signed, so Windows warns when you open it. SHA-256 of each file:\n\n\
         {CHECKSUMS_MARKER}\n"
    ));
    unmentioned(&out)
}

/// `3 changes ([compare](…))`.
fn count(since: &Since, to: &str, repo: &str) -> String {
    let changes = match since.commits.len() {
        0 => return "no changes".to_owned(),
        1 => "1 change".to_owned(),
        many => format!("{many} changes"),
    };
    format!(
        "{changes} ([compare]({repo}/compare/{}...{to}))",
        since.hash
    )
}

/// The changes a user could notice, then the rest folded.
fn push_changes(out: &mut String, commits: &[Commit], repo: &str) {
    let hidden = |commit: &&Commit| BEHIND_THE_SCENES.contains(&commit.section);
    if commits.iter().all(|commit| hidden(&commit)) {
        out.push_str("\nNothing that changes the program.\n");
    }
    push_list(out, commits.iter().filter(|commit| !hidden(commit)), repo);
    let behind = commits.iter().filter(hidden).count();
    if behind > 0 {
        out.push_str(&format!(
            "\n<details>\n<summary>Documentation, builds and tests ({behind})</summary>\n"
        ));
        push_list(out, commits.iter().filter(hidden), repo);
        out.push_str("\n</details>\n");
    }
}

/// The changelog's sections for `commits`.
fn push_list<'a>(out: &mut String, commits: impl Iterator<Item = &'a Commit>, repo: &str) {
    changelog::push_sections(out, &commits.collect::<Vec<_>>(), repo);
}

/// `text` with every `@name` broken by a zero-width space. GitHub writes to
/// the account a release body names, and a commit subject naming a package
/// (`@fontsource`) would write to a stranger every night.
fn unmentioned(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '@' && chars.peek().is_some_and(char::is_ascii_alphanumeric) {
            out.push('\u{200b}');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changelog::{BREAKING, OTHER};

    const HASH: &str = "b2d247a2ffffffffffffffffffffffffffffffff";
    const TAG: &str = "nightly-20261227-b2d247a2";

    fn commit(section: &'static str, summary: &str) -> Commit {
        Commit {
            hash: "0123456789abcdef".to_owned(),
            short: "0123456".to_owned(),
            section,
            scope: None,
            summary: summary.to_owned(),
        }
    }

    fn facts(nightly: Option<Vec<Commit>>, stable: Vec<Commit>) -> Facts {
        Facts {
            tag: TAG.to_owned(),
            hash: HASH.to_owned(),
            repo: "https://example.com/r".to_owned(),
            stable_tag: "v0.7.1".to_owned(),
            nightly: nightly.map(|commits| Since {
                hash: "aaaa".to_owned(),
                commits,
            }),
            stable: Since {
                hash: "bbbb".to_owned(),
                commits: stable,
            },
        }
    }

    #[test]
    fn a_tag_names_a_date_and_the_commit_it_is_built_from() {
        assert!(names(TAG, HASH), "the date and the first eight");
        for wrong in [
            "v0.7.1",
            "nightly",
            "nightly-20261227",
            "nightly-2026122-b2d247a2",
            "nightly-20261227-b2d247a",
            "nightly-20261227-deadbeef",
        ] {
            assert!(!names(wrong, HASH), "`{wrong}` is not this build's");
        }
        assert_eq!(date(TAG).as_deref(), Some("2026-12-27"), "for the title");
    }

    #[test]
    fn the_changes_since_the_last_nightly_lead_with_their_references() {
        let text = render(&facts(
            Some(vec![
                commit("Added", "a window (#477)"),
                commit("Internal", "a cache (#479)"),
            ]),
            vec![
                commit("Added", "a window (#477)"),
                commit("Internal", "a cache (#479)"),
                commit("Fixed", "an old fault (#470)"),
            ],
        ));
        for part in [
            "# Strobe nightly 2026-12-27",
            "Since the last nightly: 2 changes \
             ([compare](https://example.com/r/compare/aaaa...b2d247a2",
            "Since v0.7.1: 3 changes ([compare](https://example.com/r/compare/bbbb...b2d247a2",
            "- a window ([#477](https://example.com/r/pull/477)) \
             ([`0123456`](https://example.com/r/commit/0123456789abcdef))",
            "<summary>Documentation, builds and tests (1)</summary>",
            "<summary>Everything since v0.7.1</summary>",
            CHECKSUMS_MARKER,
        ] {
            assert!(text.contains(part), "missing `{part}` in:\n{text}");
        }
        let (visible, _) = text.split_once("<details>").unwrap_or((&text, ""));
        assert!(
            visible.contains("a window") && !visible.contains("a cache"),
            "what a user notices is not folded, and a CI change is:\n{visible}"
        );
        assert!(
            !visible.contains("an old fault"),
            "an older change is not in tonight's list:\n{visible}"
        );
    }

    #[test]
    fn the_first_nightly_lists_the_changes_since_the_release() {
        let text = render(&facts(None, vec![commit("Fixed", "a fault (#1)")]));
        assert!(
            text.contains("## Since v0.7.1") && !text.contains("last nightly"),
            "there is no nightly to compare with:\n{text}"
        );
        assert!(
            text.contains("Since v0.7.1: 1 change ("),
            "one is singular:\n{text}"
        );
    }

    #[test]
    fn a_night_of_docs_says_the_program_did_not_change() {
        let text = render(&facts(
            Some(vec![commit("Documentation", "a page (#2)")]),
            Vec::new(),
        ));
        assert!(
            text.contains("Nothing that changes the program."),
            "said, not left blank:\n{text}"
        );
    }

    #[test]
    fn notes_too_long_for_github_leave_the_old_list_to_its_link() {
        let many: Vec<Commit> = (0..2_000)
            .map(|n| commit("Added", &format!("{} (#{n})", "long ".repeat(12))))
            .collect();
        let text = render(&facts(Some(vec![commit("Fixed", "tonight's (#3)")]), many));
        assert!(
            text.chars().count() <= BODY_LIMIT,
            "GitHub refuses a longer body"
        );
        assert!(
            text.contains("tonight's") && text.contains("2000 changes ([compare]("),
            "tonight's list and the link stay:\n{text}"
        );
    }

    #[test]
    fn a_package_name_in_a_subject_notifies_nobody() {
        assert_eq!(
            unmentioned("fonts from @fontsource, a@ b @ c"),
            "fonts from @\u{200b}fontsource, a@ b @ c",
            "only what GitHub would read as an account"
        );
    }

    #[test]
    fn every_folded_heading_is_one_the_changelog_has() {
        for heading in BEHIND_THE_SCENES {
            assert!(
                changelog::SECTIONS.iter().any(|(name, _)| *name == heading),
                "`{heading}` is no changelog heading, so nothing would be folded"
            );
        }
        for shown in [BREAKING, OTHER] {
            assert!(
                !BEHIND_THE_SCENES.contains(&shown),
                "`{shown}` may change the program"
            );
        }
    }
}

// ============================================================================
// Module:       strobe_app::assistant::proposal
// Description:  A reply's edits worked out against the Editor's tabs: each
//               file's text before and after, the blocks refused, and putting
//               the result in the tabs when the person accepts it.
//
// Dependencies: std; thiserror; crate::editor (Doc); super::reply
// ============================================================================

//! What a reply would do, before it does it (D1355).
//!
//! [`Proposal::new`] applies the blocks to copies of the tabs' text, in the
//! order written, so a later block sees what an earlier one did. A block's
//! lines must be in its file exactly once, as whole lines; otherwise it is
//! [`Refused`] and the others still apply. Nothing here reads or writes a
//! file. [`Proposal::accept`] puts the new text in the tabs as unsaved edits,
//! and leaves alone a file edited since the proposal was made.

use super::reply::{Defect, Edit, Parsed};
use crate::editor::{Doc, SCENE_JSON};
use std::path::PathBuf;

/// Why a block is not part of the proposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Why {
    /// The block itself cannot be read.
    #[error("{0}")]
    Unusable(Defect),
    /// The Editor has no such file open. A reply cannot make files.
    #[error("the scene has no such file")]
    NoSuchFile,
    /// The lines to find are not in the file.
    #[error("the lines to find are not in the file")]
    Missing,
    /// The lines to find are in the file more than once.
    #[error("the lines to find are in the file {0} times")]
    Ambiguous(usize),
}

/// A block that was not applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// Which block of the reply, from 1.
    pub block: usize,
    /// The file it named, if it named one.
    pub file: Option<String>,
    /// Why.
    pub why: Why,
}

/// One file as it is and as the reply would have it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// The tab's file name.
    pub file: String,
    /// The tab's text when the proposal was made.
    pub old: String,
    /// The text proposed.
    pub new: String,
}

/// What [`Proposal::accept`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Accepted {
    /// The files whose tabs now hold the proposed text, unsaved.
    pub written: Vec<String>,
    /// The files left alone: edited or closed since the proposal was made, or
    /// another scene's.
    pub stale: Vec<String>,
}

/// A reply's edits, not yet made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    /// The scene folder it was made for.
    dir: PathBuf,
    files: Vec<FileChange>,
    refused: Vec<Refused>,
}

impl Proposal {
    /// Works out what `reply`'s blocks would do to `doc`'s tabs.
    pub fn new(doc: &Doc, reply: &Parsed) -> Self {
        let mut files: Vec<FileChange> = Vec::new();
        let mut refused = Vec::new();
        for (index, block) in reply.blocks.iter().enumerate() {
            let applied = match (&block.edit, &block.file) {
                (Err(defect), _) => Err(Why::Unusable(*defect)),
                (Ok(_), None) => Err(Why::Unusable(Defect::NoFile)),
                (Ok(edit), Some(file)) => change(doc, &mut files, file, edit),
            };
            if let Err(why) = applied {
                refused.push(Refused {
                    block: index + 1,
                    file: block.file.clone(),
                    why,
                });
            }
        }
        // Blocks that undo one another leave nothing to accept.
        files.retain(|change| change.old != change.new);
        Self {
            dir: doc.dir.clone(),
            files,
            refused,
        }
    }

    /// The files it would change.
    pub fn files(&self) -> &[FileChange] {
        &self.files
    }

    /// The blocks it could not use.
    pub fn refused(&self) -> &[Refused] {
        &self.refused
    }

    /// Puts the proposed text in `doc`'s tabs, as unsaved edits the Editor
    /// can undo ([`Doc::replace_text`]). Nothing is written to disk.
    pub fn accept(self, doc: &mut Doc) -> Accepted {
        let mut accepted = Accepted::default();
        let same_scene = doc.dir == self.dir;
        for change in self.files {
            let unchanged = same_scene
                && doc
                    .tab_index(&change.file)
                    .and_then(|index| doc.tabs.get(index))
                    .is_some_and(|tab| tab.text == change.old);
            if unchanged && doc.replace_text(&change.file, change.new) {
                if change.file == SCENE_JSON {
                    // The refusal was about the text before this edit.
                    doc.invalid = None;
                }
                accepted.written.push(change.file);
            } else {
                accepted.stale.push(change.file);
            }
        }
        accepted
    }

    /// Throws the proposal away; the tabs are as they were.
    pub fn discard(self) {
        drop(self);
    }
}

/// Applies `edit` to `file` as `files` has it so far.
fn change(doc: &Doc, files: &mut Vec<FileChange>, file: &str, edit: &Edit) -> Result<(), Why> {
    if let Some(change) = files.iter_mut().find(|change| change.file == file) {
        change.new = apply(&change.new, edit)?;
        return Ok(());
    }
    let tab = doc
        .tab_index(file)
        .and_then(|index| doc.tabs.get(index))
        .ok_or(Why::NoSuchFile)?;
    let new = apply(&tab.text, edit)?;
    files.push(FileChange {
        file: tab.file.clone(),
        old: tab.text.clone(),
        new,
    });
    Ok(())
}

/// `text` with `edit` made where its lines are, when they are there once.
///
/// Lines are compared without their `\r`; if that finds no place, again with
/// all trailing whitespace ignored. Either way two places refuse the block,
/// and leading whitespace counts. Lines written into a text with `\r\n` ends
/// get the same.
fn apply(text: &str, edit: &Edit) -> Result<String, Why> {
    let lines: Vec<&str> = text.split('\n').collect();
    let without_cr = |line| str::strip_suffix(line, '\r').unwrap_or(line);
    let at = match place(&lines, &edit.search, without_cr) {
        Err(Why::Missing) => place(&lines, &edit.search, str::trim_end),
        found => found,
    }?;
    let end = at + edit.search.len();
    let crlf = text.contains("\r\n");
    // Whether the last line replaced had a line end of its own to keep: the
    // file's last line may have none.
    let ended = lines.get(end - 1).is_some_and(|line| line.ends_with('\r'));
    let replace = edit.replace.iter().enumerate().map(|(index, line)| {
        let last = index + 1 == edit.replace.len();
        let cr = if last { ended } else { crlf };
        if cr {
            format!("{line}\r")
        } else {
            line.clone()
        }
    });
    let mut new: Vec<String> = lines
        .iter()
        .take(at)
        .map(|line| (*line).to_owned())
        .collect();
    new.extend(replace);
    new.extend(lines.iter().skip(end).map(|line| (*line).to_owned()));
    // Deleting an unterminated last line leaves the one before it last.
    if edit.replace.is_empty()
        && end == lines.len()
        && !ended
        && let Some(line) = new.last_mut()
        && line.ends_with('\r')
    {
        line.pop();
    }
    Ok(new.join("\n"))
}

/// The one line of `lines` where `wanted` starts, both read through `read`.
fn place<'a>(
    lines: &[&'a str],
    wanted: &'a [String],
    read: impl Fn(&'a str) -> &'a str,
) -> Result<usize, Why> {
    // Every place, overlapping ones included: two places are two readings.
    let mut places = lines
        .windows(wanted.len().max(1))
        .enumerate()
        .filter(|(_, window)| {
            window.len() == wanted.len()
                && window
                    .iter()
                    .zip(wanted)
                    .all(|(line, want)| read(line) == read(want))
        })
        .map(|(at, _)| at);
    let at = places.next().ok_or(Why::Missing)?;
    match places.count() {
        0 => Ok(at),
        others => Err(Why::Ambiguous(others + 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::reply::parse;
    use anyhow::{Context as _, Result};

    const SHADER: &str = "float a = 1.0;\nfloat b = 2.0;\nfloat a2 = 1.0;\n}\n}\n";

    fn doc() -> Doc {
        Doc::in_memory(
            "scenes/x",
            "x",
            &[("main.glsl", SHADER), ("scene.json", "{\n  \"a\": 1\n}\n")],
        )
    }

    fn block(file: &str, search: &str, replace: &str) -> String {
        format!("FILE: {file}\n<<<<<<< SEARCH\n{search}\n=======\n{replace}\n>>>>>>> REPLACE\n")
    }

    fn texts(doc: &Doc) -> Vec<&str> {
        doc.tabs.iter().map(|tab| tab.text.as_str()).collect()
    }

    #[test]
    fn two_files_change_and_only_on_accept() {
        let mut doc = doc();
        let reply = parse(&format!(
            "{}{}{}",
            block("main.glsl", "float b = 2.0;", "float b = 3.0;"),
            block("scene.json", "  \"a\": 1", "  \"a\": 2"),
            // Sees what the first block did.
            block("main.glsl", "float b = 3.0;", "float b = 4.0;"),
        ));
        let proposal = Proposal::new(&doc, &reply);
        assert_eq!(proposal.refused(), [], "nothing refused");
        let names: Vec<_> = proposal.files().iter().map(|f| f.file.as_str()).collect();
        assert_eq!(names, ["main.glsl", "scene.json"], "once each");
        assert!(!doc.is_dirty(), "proposing changes nothing");
        let accepted = proposal.accept(&mut doc);
        assert_eq!(accepted.written, ["main.glsl", "scene.json"], "both");
        assert!(accepted.stale.is_empty(), "none left");
        assert_eq!(
            texts(&doc),
            [
                "float a = 1.0;\nfloat b = 4.0;\nfloat a2 = 1.0;\n}\n}\n",
                "{\n  \"a\": 2\n}\n"
            ],
            "the new text, line ends kept"
        );
        assert!(
            doc.tabs.iter().all(crate::editor::Tab::is_dirty),
            "unsaved, not written"
        );
    }

    #[test]
    fn discard_leaves_the_tabs_alone() {
        let doc = doc();
        let reply = parse(&block("main.glsl", "float b = 2.0;", "gone"));
        Proposal::new(&doc, &reply).discard();
        assert!(!doc.is_dirty(), "as it was");
    }

    #[test]
    fn a_missing_or_double_match_is_refused_and_named() {
        let doc = doc();
        let reply = parse(&format!(
            "{}{}{}{}{}",
            block("main.glsl", "float c = 0.0;", "x"),
            // Part of a line is not the line.
            block("main.glsl", "a = 1.0;", "x"),
            block("main.glsl", "}", "x"),
            block("nope.glsl", "}", "x"),
            "FILE: main.glsl\n<<<<<<< SEARCH\nx\n",
        ));
        let proposal = Proposal::new(&doc, &reply);
        let refused: Vec<_> = proposal
            .refused()
            .iter()
            .map(|r| (r.block, r.file.as_deref(), r.why))
            .collect();
        assert_eq!(
            refused,
            [
                (1, Some("main.glsl"), Why::Missing),
                (2, Some("main.glsl"), Why::Missing),
                (3, Some("main.glsl"), Why::Ambiguous(2)),
                (4, Some("nope.glsl"), Why::NoSuchFile),
                (5, Some("main.glsl"), Why::Unusable(Defect::Unterminated)),
            ],
            "each with its reason"
        );
        assert!(proposal.files().is_empty(), "nothing to accept");
    }

    #[test]
    fn overlapping_places_count_and_deletion_takes_the_line() -> Result<()> {
        let doc = Doc::in_memory("d", "d", &[("main.glsl", "x\nx\nx\ny\n")]);
        let twice = parse(&block("main.glsl", "x\nx", "z"));
        assert_eq!(
            Proposal::new(&doc, &twice).refused().first().map(|r| r.why),
            Some(Why::Ambiguous(2)),
            "x x is at line 1 and at line 2"
        );
        let delete = parse("FILE: main.glsl\n<<<<<<< SEARCH\ny\n=======\n>>>>>>> REPLACE");
        let proposal = Proposal::new(&doc, &delete);
        let change = proposal.files().first().context("a change")?;
        assert_eq!(change.new, "x\nx\nx\n", "no blank line left");
        Ok(())
    }

    #[test]
    fn a_file_edited_since_is_left_alone() {
        let mut doc = doc();
        let reply = parse(&format!(
            "{}{}",
            block("main.glsl", "float b = 2.0;", "float b = 3.0;"),
            block("scene.json", "  \"a\": 1", "  \"a\": 2"),
        ));
        let proposal = Proposal::new(&doc, &reply);
        if let Some(tab) = doc.tabs.first_mut() {
            tab.text.push_str("// typed meanwhile\n");
        }
        let accepted = proposal.clone().accept(&mut doc);
        assert_eq!(accepted.stale, ["main.glsl"], "not overwritten");
        assert_eq!(accepted.written, ["scene.json"], "the other one is");
        let mut other = Doc::in_memory("scenes/y", "y", &[("main.glsl", SHADER)]);
        let accepted = proposal.accept(&mut other);
        assert!(
            accepted.written.is_empty() && !other.is_dirty(),
            "another scene takes nothing"
        );
    }

    #[test]
    fn accepted_edits_keep_pins_on_their_text() -> Result<()> {
        let mut doc = doc();
        let at = SHADER.find("float a2").context("there")?;
        let id = doc
            .pin("main.glsl", at..at + "float a2".len())
            .context("a pin")?;
        let reply = parse(&block("main.glsl", "float b = 2.0;", "float b;\nfloat c;"));
        Proposal::new(&doc, &reply).accept(&mut doc);
        let excerpt = doc.excerpt(id).context("the pin is still there")?;
        assert_eq!(
            (excerpt.first_line, excerpt.text.as_str()),
            (4, "float a2"),
            "moved down a line"
        );
        Ok(())
    }

    /// What `reply` makes of `text`, or why not.
    fn applied(text: &str, search: &str, replace: &str) -> Result<String, Why> {
        let doc = Doc::in_memory("d", "d", &[]);
        let parsed = parse(&block("x", search, replace));
        let edit = parsed.blocks.first().and_then(|b| b.edit.as_ref().ok());
        assert!(doc.tabs.is_empty() && edit.is_some(), "a good block");
        edit.map_or(Err(Why::Missing), |edit| apply(text, edit))
    }

    #[test]
    fn a_crlf_file_takes_an_lf_block_and_keeps_its_line_ends() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-assistant-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("main.glsl"), "a\r\nb\r\nc\r\n")?;
        let mut doc = Doc::open(&dir, "crlf")?;
        // The reply itself may come with either line end.
        for reply in [
            block("main.glsl", "b", "B\nB2"),
            block("main.glsl", "c", "C").replace('\n', "\r\n"),
        ] {
            let proposal = Proposal::new(&doc, &parse(&reply));
            assert_eq!(proposal.refused(), [], "{reply:?}");
            proposal.accept(&mut doc);
        }
        doc.save(&dir.join("backups"))?;
        let written = std::fs::read_to_string(dir.join("main.glsl"));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            written?, "a\r\nB\r\nB2\r\nC\r\n",
            "every line ends as the file's did"
        );
        Ok(())
    }

    #[test]
    fn carriage_returns_in_a_tabs_text_are_kept_on_every_line_written() {
        let crlf = "a\r\nb\r\nc";
        for (search, replace, want) in [
            ("a", "x\ny", "x\r\ny\r\nb\r\nc"),
            ("a\nb", "x", "x\r\nc"),
            // The last line has no end, and gets none.
            ("c", "x\ny", "a\r\nb\r\nx\r\ny"),
        ] {
            assert_eq!(
                applied(crlf, search, replace).as_deref(),
                Ok(want),
                "{search:?}"
            );
        }
        let gone = parse("FILE: x\n<<<<<<< SEARCH\nc\n=======\n>>>>>>> REPLACE");
        let edit = gone.blocks.first().and_then(|b| b.edit.as_ref().ok());
        assert_eq!(
            edit.map(|edit| apply(crlf, edit)),
            Some(Ok("a\r\nb".to_owned())),
            "no lone carriage return"
        );
    }

    #[test]
    fn trailing_whitespace_is_ignored_only_when_exact_finds_nothing() {
        let text = "  a;  \n  b;\t\nc;\nc; \n";
        assert_eq!(
            applied(text, "  a;\n  b;", "  x;").as_deref(),
            Ok("  x;\nc;\nc; \n"),
            "dropped trailing spaces still match"
        );
        assert_eq!(
            applied(text, "c;", "d;").as_deref(),
            Ok("  a;  \n  b;\t\nd;\nc; \n"),
            "the exact line wins over the one that only nearly matches"
        );
        assert_eq!(
            applied("c; \nc;  \n", "c;", "d;"),
            Err(Why::Ambiguous(2)),
            "two near matches are refused"
        );
        assert_eq!(
            applied(text, "a;", "x;"),
            Err(Why::Missing),
            "leading whitespace counts"
        );
    }

    #[test]
    fn pins_after_accept_are_as_after_a_paste() -> Result<()> {
        let text = "one\ntwo\nthree\nfour\nfive\n";
        // Pins: inside the lines replaced, across their end, and below.
        let parts = ["two", "three\nfour", "five"];
        for new_lines in ["TWO\n2b\nthree", "gone\nentirely", "x\ntwo\ny\nthree"] {
            let pinned = || -> Result<Doc> {
                let mut doc = Doc::in_memory("d", "d", &[("main.glsl", text)]);
                for part in parts {
                    let at = text.find(part).context("there")?;
                    doc.pin("main.glsl", at..at + part.len()).context("a pin")?;
                }
                Ok(doc)
            };
            let mut accepted = pinned()?;
            let reply = parse(&block("main.glsl", "two\nthree", new_lines));
            Proposal::new(&accepted, &reply).accept(&mut accepted);
            let mut pasted = pinned()?;
            if let Some(tab) = pasted.tabs.first_mut() {
                tab.text = text.replace("two\nthree", new_lines);
            }
            pasted.sync_pins();
            assert_eq!(accepted.pins.list(), pasted.pins.list(), "{new_lines:?}");
            let below = accepted.pins.list().last().context("the pin below")?;
            let line = 1 + accepted.tabs.first().map_or(0, |tab| {
                tab.text.lines().take_while(|line| *line != "five").count()
            });
            assert_eq!(
                (below.text.as_str(), below.first_line),
                ("five", line),
                "moved with its text"
            );
        }
        Ok(())
    }
}

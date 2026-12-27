// ============================================================================
// Module:       strobe_app::assistant::reply
// Description:  Reading a model's reply: its prose, and the edit blocks that
//               name a file and give the lines to find and what to put there.
//
// Dependencies: std; thiserror
// ============================================================================

//! The reply format (D1355). An edit is a `FILE:` line and a block of three
//! markers, each at the start of its line:
//!
//! ```text
//! FILE: main.glsl
//! <<<<<<< SEARCH
//! float glow = 0.5;
//! =======
//! float glow = 0.5 + syn_BassLevel;
//! >>>>>>> REPLACE
//! ```
//!
//! A code fence around the block, or inside it, is dropped, and `\r\n` reads
//! as `\n`. A block that cannot be used is reported with why
//! ([`Defect`]); nothing about it is guessed.

/// The marker that opens a block.
pub const SEARCH: &str = "<<<<<<< SEARCH";
/// The marker between the lines to find and their replacement.
pub const DIVIDER: &str = "=======";
/// The marker that closes a block.
pub const REPLACE: &str = ">>>>>>> REPLACE";
/// What the line naming a block's file starts with.
pub const FILE: &str = "FILE:";

/// One edit: whole lines to find, and the whole lines to put there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// The lines to find, without line ends. Never empty or all blank.
    pub search: Vec<String>,
    /// The lines that replace them; none deletes them.
    pub replace: Vec<String>,
}

/// Why a block cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Defect {
    /// No `FILE:` line before it.
    #[error("it does not say which file it edits")]
    NoFile,
    /// No `=======` line.
    #[error("it has no ======= line between the old lines and the new")]
    NoDivider,
    /// More than one `=======` line, so where the new lines start is unknown.
    #[error("it has more than one ======= line")]
    TwoDividers,
    /// The reply ended, or another block began, before `>>>>>>> REPLACE`.
    #[error("it has no >>>>>>> REPLACE line to close it")]
    Unterminated,
    /// A closing marker with no opening one.
    #[error("it closes a block that was never opened")]
    NoOpening,
    /// Nothing to find.
    #[error("it has no lines to find")]
    EmptySearch,
    /// The new lines are the old ones.
    #[error("it changes nothing")]
    NoChange,
}

/// One block of a reply, usable or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// The file it names, with `/` separators, when it names one.
    pub file: Option<String>,
    /// The edit, or why there is none.
    pub edit: Result<Edit, Defect>,
}

/// A reply, read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parsed {
    /// The text outside the blocks.
    pub prose: String,
    /// The blocks, in the order written.
    pub blocks: Vec<Block>,
}

/// A block being read.
struct Open {
    file: Option<String>,
    search: Vec<String>,
    replace: Vec<String>,
    dividers: usize,
}

impl Open {
    fn push(&mut self, line: &str) {
        if self.dividers == 0 {
            self.search.push(line.to_owned());
        } else {
            self.replace.push(line.to_owned());
        }
    }

    /// Takes the next block's `FILE:` line back off the end of this one.
    fn take_next_heading(&mut self) -> Option<String> {
        let lines = if self.dividers == 0 {
            &mut self.search
        } else {
            &mut self.replace
        };
        while let Some(line) = lines.pop() {
            if let Some(name) = file_name(&line) {
                return Some(name);
            }
            if !(line.trim().is_empty() || line.trim_start().starts_with("```")) {
                break;
            }
        }
        None
    }

    /// The block, once closed or given up on.
    fn close(self, closed: bool) -> Block {
        let Self {
            file,
            search,
            replace,
            dividers,
        } = self;
        let search = unfenced(search);
        let replace = unfenced(replace);
        let edit = if !closed {
            Err(Defect::Unterminated)
        } else if dividers == 0 {
            Err(Defect::NoDivider)
        } else if dividers > 1 {
            Err(Defect::TwoDividers)
        } else if file.is_none() {
            Err(Defect::NoFile)
        } else if search.iter().all(|line| line.trim().is_empty()) {
            Err(Defect::EmptySearch)
        } else if search == replace {
            Err(Defect::NoChange)
        } else {
            Ok(Edit { search, replace })
        };
        Block { file, edit }
    }
}

/// Reads `reply`.
pub fn parse(reply: &str) -> Parsed {
    let mut blocks = Vec::new();
    let mut prose: Vec<&str> = Vec::new();
    let mut open: Option<Open> = None;
    // A code fence that wrapped a block, whose other half is still to come.
    let mut fenced = false;
    for line in reply.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let marker = line.trim_end();
        if marker == SEARCH {
            // This block's heading may be among the lines of one that was
            // never closed.
            let file = if let Some(mut unclosed) = open.take() {
                let file = unclosed.take_next_heading();
                blocks.push(unclosed.close(false));
                file
            } else {
                let (file, took_fence) = take_heading(&mut prose);
                fenced |= took_fence;
                file
            };
            open = Some(Open {
                file,
                search: Vec::new(),
                replace: Vec::new(),
                dividers: 0,
            });
        } else if let Some(block) = open.as_mut() {
            if marker == REPLACE {
                if let Some(block) = open.take() {
                    blocks.push(block.close(true));
                }
            } else if marker == DIVIDER {
                block.dividers += 1;
            } else {
                block.push(line);
            }
        } else if marker == REPLACE {
            blocks.push(Block {
                file: None,
                edit: Err(Defect::NoOpening),
            });
        } else if fenced && line.trim() == "```" {
            fenced = false;
        } else {
            prose.push(line);
        }
    }
    if let Some(unclosed) = open {
        blocks.push(unclosed.close(false));
    }
    Parsed {
        prose: prose.join("\n").trim().to_owned(),
        blocks,
    }
}

/// Takes the lines that introduce a block off the end of `prose`: blank ones,
/// the `FILE:` line and a fence that opens around them. Returns the file
/// named and whether a fence was taken.
fn take_heading(prose: &mut Vec<&str>) -> (Option<String>, bool) {
    let mut file = None;
    let mut fence = false;
    while let Some(line) = prose.last() {
        if line.trim().is_empty() {
            prose.pop();
        } else if file.is_none()
            && let Some(name) = file_name(line)
        {
            file = Some(name);
            prose.pop();
        } else if !fence && opens_a_fence(prose) {
            fence = true;
            prose.pop();
        } else {
            break;
        }
    }
    (file, fence)
}

/// Whether the last line of `prose` opens a code fence, rather than closing
/// one an earlier line opened.
fn opens_a_fence(prose: &[&str]) -> bool {
    let is_fence = |line: &&str| line.trim_start().starts_with("```");
    prose.last().is_some_and(is_fence)
        && prose.iter().filter(|line| is_fence(line)).count() % 2 == 1
}

/// The file a `FILE:` line names. Models dress such a line up as a heading, in
/// bold or in backticks, so those are taken off.
fn file_name(line: &str) -> Option<String> {
    let dressing = |c: char| c.is_whitespace() || matches!(c, '#' | '*' | '`' | '>');
    let line = line.trim_matches(dressing);
    let head = line.get(..FILE.len())?;
    if !head.eq_ignore_ascii_case(FILE) {
        return None;
    }
    let name = line.get(FILE.len()..)?.trim_matches(dressing);
    let name = name.replace('\\', "/");
    let name = name.strip_prefix("./").unwrap_or(&name);
    (!name.is_empty()).then(|| name.to_owned())
}

/// `lines` without a code fence that wraps all of them. GLSL, JSON and
/// JavaScript files hold no line of three backticks at both ends.
fn unfenced(mut lines: Vec<String>) -> Vec<String> {
    let wrapped = lines.len() >= 2
        && lines.first().is_some_and(|line| line.starts_with("```"))
        && lines.last().is_some_and(|line| line.trim_end() == "```");
    if wrapped {
        lines.pop();
        lines.remove(0);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context as _, Result};

    fn edit(search: &[&str], replace: &[&str]) -> Result<Edit, Defect> {
        let owned = |lines: &[&str]| lines.iter().map(|line| (*line).to_owned()).collect();
        Ok(Edit {
            search: owned(search),
            replace: owned(replace),
        })
    }

    #[test]
    fn several_blocks_and_their_prose_are_read() {
        let reply = "Brighter, and a new default.\n\nFILE: main.glsl\n<<<<<<< SEARCH\n\
                     float a = 1.0;\n=======\nfloat a = 2.0;\nfloat b = a;\n>>>>>>> REPLACE\n\n\
                     And the control:\n\n**FILE: `scene.json`**\n<<<<<<< SEARCH\n  \"x\": 1\n\
                     =======\n>>>>>>> REPLACE\nDone.";
        let parsed = parse(reply);
        assert_eq!(
            parsed.blocks,
            [
                Block {
                    file: Some("main.glsl".to_owned()),
                    edit: edit(&["float a = 1.0;"], &["float a = 2.0;", "float b = a;"]),
                },
                Block {
                    file: Some("scene.json".to_owned()),
                    edit: edit(&["  \"x\": 1"], &[]),
                },
            ],
            "both blocks, the second one a deletion"
        );
        assert_eq!(
            parsed.prose, "Brighter, and a new default.\n\nAnd the control:\nDone.",
            "the rest"
        );
    }

    #[test]
    fn fences_around_or_inside_a_block_are_dropped() {
        let around = "Here:\n\n```glsl\nFILE: passes\\a.glsl\n<<<<<<< SEARCH\nx\n=======\ny\n\
                      >>>>>>> REPLACE\n```\nOK";
        let inside = "Here:\n\nFILE: ./passes/a.glsl\n```\n<<<<<<< SEARCH\n```glsl\nx\n```\n\
                      =======\n```glsl\ny\n```\n>>>>>>> REPLACE\n```\nOK";
        for reply in [around, inside] {
            let parsed = parse(reply);
            assert_eq!(
                parsed.blocks,
                [Block {
                    file: Some("passes/a.glsl".to_owned()),
                    edit: edit(&["x"], &["y"]),
                }],
                "{reply}"
            );
            assert_eq!(parsed.prose, "Here:\nOK", "no stray fence: {reply}");
        }
    }

    #[test]
    fn an_example_fence_before_a_block_stays_whole() {
        let reply = "```\nexample\n```\nFILE: a\n<<<<<<< SEARCH\nx\n=======\ny\n>>>>>>> REPLACE";
        assert_eq!(parse(reply).prose, "```\nexample\n```", "kept");
    }

    #[test]
    fn crlf_reads_as_lf_and_non_ascii_survives() -> Result<()> {
        let reply = "Überblend ✨\r\nFILE: main.glsl\r\n<<<<<<< SEARCH\r\n// π ≈ 3\r\n=======\r\n\
                     // τ ≈ 6 — 日本\r\n>>>>>>> REPLACE\r\n";
        let parsed = parse(reply);
        assert_eq!(parsed.prose, "Überblend ✨", "prose");
        let block = parsed.blocks.first().context("a block")?;
        assert_eq!(
            block.edit,
            edit(&["// π ≈ 3"], &["// τ ≈ 6 — 日本"]),
            "no carriage returns"
        );
        // A multi-byte character where `FILE:` would end must not split.
        assert_eq!(file_name("FILÉ: x"), None, "not a file line");
        Ok(())
    }

    #[test]
    fn a_block_that_cannot_be_used_says_why() {
        for (reply, why) in [
            (
                "<<<<<<< SEARCH\nx\n=======\ny\n>>>>>>> REPLACE",
                Defect::NoFile,
            ),
            (
                "FILE: a\n<<<<<<< SEARCH\nx\n>>>>>>> REPLACE",
                Defect::NoDivider,
            ),
            (
                "FILE: a\n<<<<<<< SEARCH\nx\n=======\ny\n=======\n>>>>>>> REPLACE",
                Defect::TwoDividers,
            ),
            (
                "FILE: a\n<<<<<<< SEARCH\nx\n=======\ny",
                Defect::Unterminated,
            ),
            ("text\n>>>>>>> REPLACE", Defect::NoOpening),
            (
                "FILE: a\n<<<<<<< SEARCH\n\n=======\ny\n>>>>>>> REPLACE",
                Defect::EmptySearch,
            ),
            (
                "FILE: a\n<<<<<<< SEARCH\nx\n=======\nx\n>>>>>>> REPLACE",
                Defect::NoChange,
            ),
        ] {
            let parsed = parse(reply);
            let edits: Vec<_> = parsed.blocks.into_iter().map(|block| block.edit).collect();
            assert_eq!(edits, [Err(why)], "{reply}");
        }
    }

    #[test]
    fn a_bad_block_does_not_take_the_next_one_with_it() {
        let reply = "FILE: a\n<<<<<<< SEARCH\nlost\nFILE: b\n<<<<<<< SEARCH\nx\n=======\ny\n\
                     >>>>>>> REPLACE\n<<<<<<< SEARCH\np\n=======\nq\n>>>>>>> REPLACE";
        let parsed = parse(reply);
        let edits: Vec<_> = parsed.blocks.into_iter().map(|block| block.edit).collect();
        assert_eq!(
            edits,
            [
                Err(Defect::Unterminated),
                edit(&["x"], &["y"]),
                // Each block names its file; none is carried over.
                Err(Defect::NoFile),
            ],
            "one of each"
        );
    }
}

// ============================================================================
// Module:       strobe_app::assistant::prompt
// Description:  Every word the assistant sends to a model: the system prompt
//               and the text of one turn.
//
// Dependencies: std; crate::editor (Doc, excerpts, error_location);
//               super::reply (the markers)
// ============================================================================

//! The prompts, in one place (D1355).
//!
//! The system prompt says what a scene is and fixes the reply format
//! ([`super::reply`]). A turn is the request, then what it is about: the
//! pinned excerpts, the compile error with the line it names, the scene's
//! file names and the open file whole, or as much of it as [`OPEN_FILE_CAP`]
//! allows, which the turn then says.
//!
//! Excerpts are not numbered line by line: a model asked to copy lines into a
//! `SEARCH` block copies the numbers with them. Their headings give the lines.

use crate::editor::pins::Excerpt;
use crate::editor::{Doc, error_location};
use std::fmt::Write as _;

/// The most bytes of the open file a turn carries.
pub const OPEN_FILE_CAP: usize = 48 * 1024;

/// What a conversation starts with.
pub const SYSTEM: &str = "\
You help a VJ edit a scene in Strobe, inside its code editor. Strobe plays audio-reactive GLSL \
scenes in the Synesthesia .synScene format.

A scene is a folder. main.glsl is a fragment shader that defines `vec4 renderMain(void)` and \
returns the pixel's colour; there is no `main` and no `#version`. scene.json holds TITLE, \
CONTROLS and PASSES. script.js, when there is one, is JavaScript that runs each frame. Other \
.glsl files are under passes/.

Built in, never declared: `_uv` (0 to 1), `_uvc` (centred, aspect correct), `_xy` (pixels), \
`RENDERSIZE`, `TIME`, `PASSINDEX`, and the audio uniforms such as `syn_Level`, `syn_BassLevel`, \
`syn_MidLevel`, `syn_HighLevel`, `syn_BassHits` and `syn_BeatTime`. Each control named in \
scene.json is a uniform of that name and is not declared either; a `color` control is a `vec3`. \
The desktop dialect is GLSL 3.30, and the scene should also compile as GLSL ES 3.00 where it can.

It plays live, often on an old laptop: keep shaders cheap, and do not make the whole picture \
flash rapidly.

How to reply:
- Say briefly in plain prose what you changed and why. A question that needs no change gets no \
edit blocks.
- Give every change as an edit block, exactly like this:

FILE: main.glsl
<<<<<<< SEARCH
the lines to replace, copied exactly from the file
=======
the new lines
>>>>>>> REPLACE

- Every block has its own FILE line, naming one of the scene's files. You cannot create files.
- The SEARCH lines are whole lines, copied character for character, indentation included, and \
must be in the file exactly once: add neighbouring lines until they are. Do not abbreviate with \
`...`.
- Keep blocks small, one for each place. To delete lines, leave nothing between ======= and \
>>>>>>> REPLACE. Blocks apply in order.
- The person reviews every change before it is applied.
";

/// What one turn is made of.
#[derive(Debug, Clone, Copy)]
pub struct Turn<'a> {
    /// What the person typed.
    pub request: &'a str,
    /// What they pinned.
    pub excerpts: &'a [Excerpt],
    /// The open scene.
    pub doc: &'a Doc,
    /// The compile error showing, if there is one.
    pub error: Option<&'a str>,
}

/// The text of a turn.
pub fn turn(turn: Turn<'_>) -> String {
    let Turn {
        request,
        excerpts,
        doc,
        error,
    } = turn;
    // Writing to a String cannot fail.
    let mut out = String::new();
    let _ = writeln!(out, "{}", request.trim());

    if !excerpts.is_empty() {
        let _ = writeln!(out, "\n## Pinned excerpts");
        for excerpt in excerpts {
            let Excerpt {
                file,
                first_line,
                last_line,
                text,
            } = excerpt;
            let lines = if first_line == last_line {
                format!("line {first_line}")
            } else {
                format!("lines {first_line} to {last_line}")
            };
            let _ = writeln!(out, "\n{file}, {lines}:");
            fence(&mut out, text);
        }
    }

    if let Some(error) = error {
        let _ = writeln!(out, "\n## Compile error");
        fence(&mut out, error);
        if let Some(at) = error_location(error)
            && let Some(line) = doc
                .tab_index(&at.file)
                .and_then(|index| doc.tabs.get(index))
                .and_then(|tab| tab.text.split('\n').nth(at.line - 1))
        {
            let _ = writeln!(out, "Line {} of {} is:", at.line, at.file);
            fence(&mut out, line);
        }
    }

    let _ = writeln!(out, "\n## The scene \"{}\"", doc.name);
    let names: Vec<&str> = doc.tabs.iter().map(|tab| tab.file.as_str()).collect();
    let _ = writeln!(out, "Its files: {}.", names.join(", "));

    if let Some(tab) = doc.tabs.get(doc.active) {
        let (shown, cut) = capped(&tab.text, OPEN_FILE_CAP);
        if cut {
            let _ = writeln!(
                out,
                "\n{} is open. It is too long to send whole: these are only its first {} of {} \
                 lines.",
                tab.file,
                shown.lines().count(),
                tab.text.lines().count()
            );
        } else {
            let _ = writeln!(out, "\n{} is open. All of it:", tab.file);
        }
        fence(&mut out, shown);
    }
    out
}

/// `text` between code fences.
fn fence(out: &mut String, text: &str) {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let _ = writeln!(out, "```\n{text}\n```");
}

/// The whole lines of `text` that fit in `cap` bytes, and whether any were
/// left out. A first line longer than that is cut at a character.
fn capped(text: &str, cap: usize) -> (&str, bool) {
    if text.len() <= cap {
        return (text, false);
    }
    let mut end = cap;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let head = text.get(..end).unwrap_or_default();
    let head = head
        .rfind('\n')
        .and_then(|at| head.get(..=at))
        .unwrap_or(head);
    (head, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::reply;
    use anyhow::{Context as _, Result};

    fn doc() -> Doc {
        Doc::in_memory(
            "scenes/x",
            "Aurora",
            &[
                ("main.glsl", "// head\nfloat a = 1.0;\nfloat b = c;\n"),
                ("scene.json", "{}"),
            ],
        )
    }

    #[test]
    fn the_system_prompt_fixes_the_format_the_parser_reads() {
        for marker in [reply::SEARCH, reply::DIVIDER, reply::REPLACE, reply::FILE] {
            assert!(SYSTEM.contains(marker), "{marker} is taught");
        }
        let parsed = reply::parse(SYSTEM);
        let edits: Vec<_> = parsed
            .blocks
            .iter()
            .map(|block| block.edit.is_ok())
            .collect();
        assert_eq!(edits, [true], "the example is itself a good block");
        assert!(SYSTEM.contains("renderMain"), "the scene setting");
    }

    #[test]
    fn a_turn_has_the_request_pins_error_and_open_file_in_order() -> Result<()> {
        let excerpts = [Excerpt {
            file: "main.glsl".to_owned(),
            first_line: 2,
            last_line: 3,
            text: "float a = 1.0;\nfloat b = c;\n".to_owned(),
        }];
        let text = turn(Turn {
            request: "  Fix it.\n",
            excerpts: &excerpts,
            doc: &doc(),
            error: Some("main.glsl:3: 'c' : undeclared identifier"),
        });
        assert!(text.starts_with("Fix it.\n"), "the request first: {text}");
        let mut from = 0;
        for part in [
            "## Pinned excerpts",
            "main.glsl, lines 2 to 3:\n```\nfloat a = 1.0;\nfloat b = c;\n```",
            "## Compile error",
            "undeclared identifier",
            "Line 3 of main.glsl is:\n```\nfloat b = c;\n```",
            "Its files: main.glsl, scene.json.",
            "main.glsl is open. All of it:\n```\n// head\nfloat a = 1.0;\nfloat b = c;\n```",
        ] {
            let at = text
                .get(from..)
                .and_then(|rest| rest.find(part))
                .with_context(|| format!("{part:?} is next in {text}"))?;
            from += at + part.len();
        }
        Ok(())
    }

    #[test]
    fn what_is_absent_has_no_heading() {
        let text = turn(Turn {
            request: "Hello",
            excerpts: &[],
            doc: &doc(),
            error: None,
        });
        assert!(!text.contains("Pinned"), "{text}");
        assert!(!text.contains("Compile error"), "{text}");
    }

    #[test]
    fn a_long_open_file_is_cut_at_a_line_and_says_so() {
        let long = "// é é é é é é é é\n".repeat(4000);
        let doc = Doc::in_memory("d", "d", &[("main.glsl", &long)]);
        let text = turn(Turn {
            request: "?",
            excerpts: &[],
            doc: &doc,
            error: None,
        });
        assert!(text.contains("only its first"), "it says it is cut");
        assert!(text.len() < OPEN_FILE_CAP + 1024, "and is");
        assert!(text.ends_with("é é\n```\n"), "at a line end");
        let (head, cut) = capped("ééé", 3);
        assert_eq!((head, cut), ("é", true), "never inside a character");
    }
}

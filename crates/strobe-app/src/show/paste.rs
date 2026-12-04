// ============================================================================
// Module:       strobe_app::show::paste
// Description:  Text pasted onto the cue list: a Shadertoy URL or id becomes
//               a cue, through the import the card's "Import after" uses.
//
// Dependencies: strobe-shadertoy (ShaderId)
// ============================================================================

//! Pasting a shader into the playlist (backlog U-07, D714).
//!
//! Ctrl+V (Cmd+V) with the pointer over the cue list, and no text field
//! taking the keys, reads the clipboard text here. One Shadertoy link or
//! bare id, in any form [`ShaderId::parse`] accepts, is a [`Pasted::Shader`]
//! that the pane hands to the same import as the card's "Import after"
//! (`Action::ImportCueAfter`, D229): the import worker fetches it, and the
//! scene lands after the anchor cue without being loaded by hand. Anything
//! else is [`Pasted::Not`], with the one-line reason the parser gives, so
//! a stray paste says why nothing happened instead of starting a fetch that
//! could only fail.
//!
//! Several links at once are refused, not guessed at: the app follows one
//! cue import at a time (D229's "would reopen").

use strobe_shadertoy::ShaderId;

/// What a paste onto the cue list is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pasted {
    /// One Shadertoy shader, to import and add as a cue.
    Shader(ShaderId),
    /// Not a shader; why, in one line.
    Not(String),
}

/// Reads pasted text. Surrounding whitespace and blank lines are ignored;
/// the rest must be exactly one URL or id.
pub fn read(text: &str) -> Pasted {
    let mut words = text.split_whitespace();
    let Some(first) = words.next() else {
        return Pasted::Not("the clipboard holds no text".to_string());
    };
    if words.next().is_some() {
        return Pasted::Not("paste one Shadertoy URL or id at a time".to_string());
    }
    match ShaderId::parse(first) {
        Ok(id) => Pasted::Shader(id),
        Err(why) => Pasted::Not(why.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};

    fn shader(text: &str) -> Result<String> {
        match read(text) {
            Pasted::Shader(id) => Ok(id.as_str().to_string()),
            Pasted::Not(why) => Err(anyhow!("{text:?} was refused: {why}")),
        }
    }

    #[test]
    fn links_and_ids_in_their_usual_forms_are_shaders() -> Result<()> {
        assert_eq!(shader("XsXXDn")?, "XsXXDn", "a bare id");
        assert_eq!(
            shader("https://www.shadertoy.com/view/XsXXDn")?,
            "XsXXDn",
            "the address bar"
        );
        assert_eq!(
            shader("  shadertoy.com/embed/XsXXDn?gui=true&t=10 \n")?,
            "XsXXDn",
            "an embed link with a query, padded"
        );
        assert_eq!(
            shader("\n\nhttps://www.shadertoy.com/view/4dXGR4#comments\n")?,
            "4dXGR4",
            "blank lines and a fragment"
        );
        Ok(())
    }

    #[test]
    fn anything_else_says_why_and_imports_nothing() -> Result<()> {
        for text in [
            "",
            "   \n ",
            "https://example.com/view/XsXXDn",
            "https://www.shadertoy.com/browse",
            "not-an-id",
            "XsXXDn 4dXGR4",
        ] {
            match read(text) {
                Pasted::Not(why) => assert!(!why.is_empty(), "{text:?} gives a reason"),
                Pasted::Shader(id) => {
                    return Err(anyhow!("{text:?} should be refused, read as {id}"));
                }
            }
        }
        assert_eq!(
            read("XsXXDn\nhttps://www.shadertoy.com/view/4dXGR4"),
            Pasted::Not("paste one Shadertoy URL or id at a time".to_string()),
            "two links are refused, not guessed at"
        );
        Ok(())
    }
}

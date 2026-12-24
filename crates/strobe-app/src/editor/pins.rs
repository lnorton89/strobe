// ============================================================================
// Module:       strobe_app::editor::pins
// Description:  Pinned code ranges of a document: several sections held at
//               once, kept on their text as the files change, and read back
//               as excerpts. UI-free.
//
// Dependencies: std only
// ============================================================================

//! Pinned ranges (D1328).
//!
//! egui's text field holds one selection, and drops it when the text is
//! clicked elsewhere. A [`Pins`] list is our own: any number of byte ranges
//! across a document's files, each with an id that stays the same while the
//! pin lives.
//!
//! ## Anchoring
//!
//! Each file with pins keeps the text they were last placed in. [`Pins::sync`]
//! compares it with the text now and, when they differ, moves every pin by the
//! one stretch that changed (what is left after the common start and end are
//! taken off). Comparing texts, rather than hooking each edit, catches typing,
//! paste, undo, Revert, Restore backup and a re-read from disk alike.
//!
//! - A change wholly before a pin shifts it; wholly after leaves it.
//! - A change inside a pin grows or shrinks it.
//! - A deletion of the whole pin drops it. A deletion across one end trims it.
//! - A replacement over the pin or across its end (which is what rewriting
//!   the whole file is) looks for the pinned text in the new text and takes
//!   the occurrence nearest where it was, or drops the pin.
//!
//! An insertion or deletion among repeated characters can be read at more
//! than one place; the reading that leaves the pin whole is taken.

use std::ops::Range;

/// A pin's identity, unchanged while the pin lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PinId(u64);

/// One pinned range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    /// Its identity.
    pub id: PinId,
    /// The file, as the document names it.
    pub file: String,
    /// The pinned bytes of the file's text.
    pub range: Range<usize>,
    /// The same range in chars, which is what the text field counts in.
    pub chars: Range<usize>,
    /// The first pinned line, from 1.
    pub first_line: usize,
    /// The last pinned line, from 1.
    pub last_line: usize,
    /// The pinned text.
    pub text: String,
    /// "main.glsl 40-58", for a chip. Kept so drawing does not format it.
    pub label: String,
    /// The accessible name of the chip's cross.
    pub remove_label: String,
}

impl Pin {
    /// Places the pin at `range` of `text`, and works out everything that
    /// follows from where it is.
    fn place(&mut self, text: &str, range: Range<usize>) {
        let before = text.get(..range.start).unwrap_or_default();
        let pinned = text.get(range.clone()).unwrap_or_default();
        let start_chars = before.chars().count();
        self.chars = start_chars..start_chars + pinned.chars().count();
        self.first_line = 1 + newlines(before);
        // A range that takes its line's newline does not reach the next line.
        self.last_line = self.first_line + newlines(pinned.strip_suffix('\n').unwrap_or(pinned));
        pinned.clone_into(&mut self.text);
        self.range = range;
        self.label = if self.first_line == self.last_line {
            format!("{} {}", self.file, self.first_line)
        } else {
            format!("{} {}-{}", self.file, self.first_line, self.last_line)
        };
        self.remove_label = format!("Remove pin {}", self.label);
    }
}

/// What the chat sends to a model for one pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excerpt {
    /// The file.
    pub file: String,
    /// The first line, from 1.
    pub first_line: usize,
    /// The last line, from 1.
    pub last_line: usize,
    /// Exactly the pinned text.
    pub text: String,
}

/// The pins of one document, in the order they were made.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pins {
    next: u64,
    list: Vec<Pin>,
    /// Per file with pins, the text its pins are placed in.
    anchors: Vec<(String, String)>,
}

impl Pins {
    /// The pins, oldest first.
    pub fn list(&self) -> &[Pin] {
        &self.list
    }

    /// The pin called `id`, if it is still there.
    pub fn get(&self, id: PinId) -> Option<&Pin> {
        self.list.iter().find(|pin| pin.id == id)
    }

    /// Whether nothing is pinned.
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Pins the bytes `range` of `file`, whose text is `text`. A range
    /// already pinned keeps its id. `None` when the range is not one of the
    /// text, or holds only blanks.
    pub fn add(&mut self, file: &str, text: &str, range: Range<usize>) -> Option<PinId> {
        if text
            .get(range.clone())
            .is_none_or(|pinned| pinned.trim().is_empty())
        {
            return None;
        }
        self.sync(file, text);
        if let Some(pin) = self
            .list
            .iter()
            .find(|pin| pin.file == file && pin.range == range)
        {
            return Some(pin.id);
        }
        self.next += 1;
        let id = PinId(self.next);
        let mut pin = Pin {
            id,
            file: file.to_owned(),
            range: 0..0,
            chars: 0..0,
            first_line: 1,
            last_line: 1,
            text: String::new(),
            label: String::new(),
            remove_label: String::new(),
        };
        pin.place(text, range);
        self.list.push(pin);
        if !self.anchors.iter().any(|(name, _)| name == file) {
            self.anchors.push((file.to_owned(), text.to_owned()));
        }
        Some(id)
    }

    /// Takes the pin `id` away.
    pub fn remove(&mut self, id: PinId) {
        self.list.retain(|pin| pin.id != id);
        self.forget_unused();
    }

    /// Takes every pin away.
    pub fn clear(&mut self) {
        self.list.clear();
        self.anchors.clear();
    }

    /// The files that have pins.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.anchors.iter().map(|(file, _)| file.as_str())
    }

    /// Moves `file`'s pins to where their text is in `text`. Cheap, and
    /// allocates nothing, when `text` is what they were placed in.
    pub fn sync(&mut self, file: &str, text: &str) {
        let Some((_, old)) = self.anchors.iter_mut().find(|(name, _)| name == file) else {
            return;
        };
        if old == text {
            return;
        }
        let change = Change::between(old, text);
        self.list.retain_mut(|pin| {
            if pin.file != file {
                return true;
            }
            let Some(range) = change.moved(old, text, pin) else {
                return false;
            };
            pin.place(text, range);
            true
        });
        text.clone_into(old);
        self.forget_unused();
    }

    /// Drops the pins of every file `open` says no to.
    pub fn retain_files(&mut self, open: impl Fn(&str) -> bool) {
        self.list.retain(|pin| open(&pin.file));
        self.forget_unused();
    }

    /// Forgets the texts of files with no pins left.
    fn forget_unused(&mut self) {
        let list = &self.list;
        self.anchors
            .retain(|(file, _)| list.iter().any(|pin| pin.file == *file));
    }
}

/// The one stretch that differs between two texts: `start..old_end` of the
/// old became `start..new_end` of the new.
#[derive(Debug, Clone, Copy)]
struct Change {
    start: usize,
    old_end: usize,
    new_end: usize,
}

impl Change {
    /// What changed from `old` to `new`, on char boundaries.
    fn between(old: &str, new: &str) -> Self {
        let mut start = old
            .bytes()
            .zip(new.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        while !(old.is_char_boundary(start) && new.is_char_boundary(start)) {
            start -= 1;
        }
        let limit = old.len().min(new.len()) - start;
        let mut tail = old
            .bytes()
            .rev()
            .zip(new.bytes().rev())
            .take(limit)
            .take_while(|(a, b)| a == b)
            .count();
        while !(old.is_char_boundary(old.len() - tail) && new.is_char_boundary(new.len() - tail)) {
            tail -= 1;
        }
        Self {
            start,
            old_end: old.len() - tail,
            new_end: new.len() - tail,
        }
    }

    /// A pure insertion or deletion can often be read at several places
    /// that give the same text. Takes the one that suits `pin` best.
    fn slid(self, old: &str, new: &str, pin: &Range<usize>) -> Self {
        let deletion = self.new_end == self.start;
        let insertion = self.old_end == self.start;
        if deletion == insertion {
            return self;
        }
        let (text, length) = if deletion {
            (old.as_bytes(), self.old_end - self.start)
        } else {
            (new.as_bytes(), self.new_end - self.start)
        };
        let same = |a: usize, b: usize| text.get(a).is_some() && text.get(a) == text.get(b);
        let mut low = self.start;
        while low > 0 && same(low - 1, low + length - 1) {
            low -= 1;
        }
        let mut high = self.start;
        while same(high, high + length) {
            high += 1;
        }
        let window = low..=high;
        let at = if deletion {
            // Deleting what is pinned reads so; a deletion that can be read
            // as beside the pin leaves it alone.
            if low.max(pin.end.saturating_sub(length)) <= high.min(pin.start) {
                high.min(pin.start)
            } else if low + length <= pin.start {
                high.min(pin.start - length)
            } else if high >= pin.end {
                low.max(pin.end)
            } else {
                pin.start.clamp(low, high)
            }
        } else if window.contains(&pin.start) {
            pin.start
        } else if window.contains(&pin.end) {
            pin.end
        } else {
            self.start
        };
        if !(old.is_char_boundary(at) && new.is_char_boundary(at)) {
            return self;
        }
        Self {
            start: at,
            old_end: if deletion { at + length } else { at },
            new_end: if deletion { at } else { at + length },
        }
    }

    /// Where `pin` is now, or `None` when it is gone.
    fn moved(self, old: &str, new: &str, pin: &Pin) -> Option<Range<usize>> {
        let Range { start: a, end: b } = pin.range;
        let Self {
            start,
            old_end,
            new_end,
        } = self.slid(old, new, &pin.range);
        // `x` is at or past the change's old end.
        let shifted = |x: usize| x - old_end + new_end;
        let range = if old_end <= a {
            shifted(a)..shifted(b)
        } else if start >= b {
            a..b
        } else {
            let covers = start <= a && b <= old_end;
            let inside = a <= start && old_end <= b;
            if inside && !covers {
                a..shifted(b)
            } else if new_end == start {
                if covers {
                    return None;
                }
                if start < a {
                    start..shifted(b)
                } else {
                    a..start
                }
            } else {
                let found = new
                    .match_indices(pin.text.as_str())
                    .map(|(at, _)| at)
                    .min_by_key(|at| at.abs_diff(a))?;
                found..found + pin.text.len()
            }
        };
        new.get(range.clone())
            .is_some_and(|text| !text.trim().is_empty())
            .then_some(range)
    }
}

/// How many newlines `text` has.
fn newlines(text: &str) -> usize {
    text.bytes().filter(|byte| *byte == b'\n').count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context as _, Result};

    const SHADER: &str = "// head\nfloat a = 1.0;\nfloat b = 2.0;\nfloat c = 3.0;\n// tail\n";

    /// One pin on `part` of [`SHADER`].
    fn pinned(part: &str) -> Result<(Pins, PinId)> {
        let at = SHADER.find(part).context("the part is in the shader")?;
        let mut pins = Pins::default();
        let id = pins
            .add("main.glsl", SHADER, at..at + part.len())
            .context("a pin")?;
        Ok((pins, id))
    }

    /// The pinned text and lines after `new`, or `None` when dropped.
    fn after(part: &str, new: &str) -> Result<Option<(String, usize, usize)>> {
        let (mut pins, id) = pinned(part)?;
        pins.sync("main.glsl", new);
        Ok(pins.get(id).map(|pin| {
            assert_eq!(
                new.get(pin.range.clone()),
                Some(pin.text.as_str()),
                "the range holds the pin's text"
            );
            (pin.text.clone(), pin.first_line, pin.last_line)
        }))
    }

    const B: &str = "float b = 2.0;\n";

    fn some(text: &str, first: usize, last: usize) -> Option<(String, usize, usize)> {
        Some((text.to_owned(), first, last))
    }

    #[test]
    fn a_new_pin_knows_its_lines_and_label() -> Result<()> {
        let (pins, id) = pinned("float a = 1.0;\nfloat b = 2.0;\n")?;
        let pin = pins.get(id).context("the pin")?;
        assert_eq!(
            (pin.first_line, pin.last_line, pin.label.as_str()),
            (2, 3, "main.glsl 2-3"),
            "a trailing newline does not reach line 4"
        );
        let (pins, id) = pinned("b = 2.0")?;
        let pin = pins.get(id).context("the pin")?;
        assert_eq!(pin.label, "main.glsl 3", "one line");
        Ok(())
    }

    #[test]
    fn edits_around_a_pin_shift_or_leave_it() -> Result<()> {
        let before = SHADER.replace("// head\n", "// a longer head\n// and more\n");
        assert_eq!(after(B, &before)?, some(B, 4, 4), "shifted down");
        let behind = SHADER.replace("// tail", "// the tail, longer");
        assert_eq!(after(B, &behind)?, some(B, 3, 3), "unmoved");
        let above = SHADER.replace(B, &format!("float n;\n{B}"));
        assert_eq!(after(B, &above)?, some(B, 4, 4), "a line typed above");
        let below = SHADER.replace(B, &format!("{B}float n;\n"));
        assert_eq!(after(B, &below)?, some(B, 3, 3), "a line typed below");
        let gone = SHADER.replace("float a = 1.0;\n", "");
        assert_eq!(after(B, &gone)?, some(B, 2, 2), "the line above deleted");
        Ok(())
    }

    #[test]
    fn an_edit_inside_grows_or_shrinks_a_pin() -> Result<()> {
        let grown = SHADER.replace("2.0", "2.0 * TIME");
        assert_eq!(
            after(B, &grown)?,
            some("float b = 2.0 * TIME;\n", 3, 3),
            "grown"
        );
        let shrunk = SHADER.replace("b = 2.0", "b=2.");
        assert_eq!(after(B, &shrunk)?, some("float b=2.;\n", 3, 3), "shrunk");
        let split = SHADER.replace("float b = ", "float b =\n    ");
        assert_eq!(
            after(B, &split)?,
            some("float b =\n    2.0;\n", 3, 4),
            "a line break inside"
        );
        Ok(())
    }

    #[test]
    fn deleting_a_pins_whole_range_drops_it() -> Result<()> {
        assert_eq!(after(B, &SHADER.replace(B, ""))?, None, "the line");
        // Its neighbours start as it does, so the deletion reads at several
        // places; the pin must still be the thing deleted.
        assert_eq!(
            after("float b = 2.0;", &SHADER.replace(B, ""))?,
            None,
            "the line, pinned without its newline"
        );
        assert_eq!(
            after("float b = 2.0;\nfloat ", &SHADER.replace(B, ""))?,
            some("float ", 3, 3),
            "one line of a longer pin"
        );
        assert_eq!(after(B, "")?, None, "the whole text");
        Ok(())
    }

    #[test]
    fn deleting_across_one_end_trims_a_pin() -> Result<()> {
        let new = SHADER.replace("1.0;\nfloat b", "");
        assert_eq!(after(B, &new)?, some(" = 2.0;\n", 2, 2), "its start");
        let new = SHADER.replace(" 2.0;\nfloat c", "");
        assert_eq!(after(B, &new)?, some("float b =", 3, 3), "its end");
        Ok(())
    }

    #[test]
    fn a_whole_file_replacement_finds_the_pinned_text_again() -> Result<()> {
        let rewritten = format!("#define NEW\nvoid x() {{}}\n\n{B}// different tail\n");
        assert_eq!(after(B, &rewritten)?, some(B, 4, 4), "found again");
        assert_eq!(
            after(B, "void main() {}\n")?,
            None,
            "no longer there, so dropped"
        );
        // Of two copies, the one nearest where the pin was.
        let twice = format!("{B}x\nx\nx\nx\nx\n// head\nfloat a = 9.0;\n{B}y\n");
        assert_eq!(after(B, &twice)?, some(B, 1, 1), "nearest by position");
        Ok(())
    }

    #[test]
    fn chars_and_bytes_differ_on_non_ascii_text() -> Result<()> {
        let text = "// Überblend ✨\nfloat π = 3.14; // π\nfloat e;\n";
        let part = "float π = 3.14;";
        let at = text.find(part).context("there")?;
        let mut pins = Pins::default();
        let id = pins
            .add("main.glsl", text, at..at + part.len())
            .context("a pin")?;
        let pin = pins.get(id).context("the pin")?;
        assert_eq!(pin.chars, 15..30, "counted in chars");
        assert_eq!(pin.range, 18..34, "counted in bytes");
        assert_eq!(pin.first_line, 2, "line");
        // Change one multi-byte char for another before and inside: the
        // change must fall on char boundaries, not mid-byte.
        pins.sync("main.glsl", &text.replace("Ü", "Ö"));
        assert_eq!(pins.get(id).map(|p| p.text.as_str()), Some(part), "kept");
        pins.sync("main.glsl", &text.replace("π = 3.14;", "τ = 6.28;"));
        assert_eq!(pins.get(id), None, "rewritten across its end");
        Ok(())
    }

    #[test]
    fn a_range_is_refused_when_blank_or_not_of_the_text() {
        let mut pins = Pins::default();
        assert_eq!(pins.add("a", "x  \n", 1..4), None, "blanks");
        assert_eq!(pins.add("a", "x", 0..9), None, "past the end");
        assert_eq!(pins.add("a", "é", 0..1), None, "inside a char");
        assert!(pins.is_empty(), "nothing pinned");
    }

    #[test]
    fn remove_and_clear_take_pins_away_and_ids_are_not_reused() -> Result<()> {
        let mut pins = Pins::default();
        let first = pins.add("a", "one two", 0..3).context("first")?;
        assert_eq!(pins.add("a", "one two", 0..3), Some(first), "no duplicate");
        let second = pins.add("b", "three", 0..5).context("second")?;
        pins.remove(first);
        assert_eq!(pins.files().collect::<Vec<_>>(), ["b"], "a's text let go");
        let third = pins.add("a", "one two", 0..3).context("third")?;
        assert!(third != first && third != second, "a new id");
        pins.clear();
        assert!(pins.is_empty() && pins.files().next().is_none(), "cleared");
        Ok(())
    }
}

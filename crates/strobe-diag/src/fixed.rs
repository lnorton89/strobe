// ============================================================================
// Module:       strobe_diag::fixed
// Description:  Text writers that never allocate, for the native crash path:
//               a writer into a buffer reserved in advance, a byte counter,
//               a one-line filter, and "the newest parts that fit".
//
// Dependencies: std only
// ============================================================================

//! Writing text without the allocator.
//!
//! The native crash handler runs after the process has faulted, possibly
//! inside the allocator with its lock held. Anything it formats must go
//! into memory reserved before the crash: [`Fixed`] writes into a `Vec`
//! whose capacity was set when capture was armed and never grows it, so a
//! message that does not fit is cut, not reallocated (R-04).
//!
//! `core::fmt` itself does not allocate: integers, floats and `&str` are
//! formatted on the stack. Only `Display` code that builds a `String` does,
//! so the crash path formats plain data (`&str`, numbers, `Arc<str>`) and
//! the `Display` impls it calls write straight to the formatter.

use std::fmt::{self, Display, Write};

/// A [`fmt::Write`] into a buffer whose capacity was reserved in advance.
/// It never grows the buffer: text past the capacity is dropped, cut on a
/// character boundary, and the writer reports success so a cut message is
/// still sent.
pub(crate) struct Fixed<'a> {
    buffer: &'a mut Vec<u8>,
}

impl<'a> Fixed<'a> {
    /// Empties `buffer` (keeping its capacity) and writes into it.
    pub(crate) fn new(buffer: &'a mut Vec<u8>) -> Self {
        buffer.clear();
        Self { buffer }
    }

    /// What was written.
    pub(crate) fn bytes(&self) -> &[u8] {
        self.buffer
    }
}

impl Write for Fixed<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let room = self.buffer.capacity() - self.buffer.len();
        let mut end = text.len().min(room);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        // Within the reserved capacity, so no reallocation.
        self.buffer.extend_from_slice(&text.as_bytes()[..end]);
        Ok(())
    }
}

/// Counts the bytes written to it and keeps none.
#[derive(Default)]
struct Count(usize);

impl Write for Count {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0 += text.len();
        Ok(())
    }
}

/// The length of `value`'s text, measured without keeping it.
fn measured(value: &impl Display) -> usize {
    let mut count = Count::default();
    // Count never fails; a Display that does is measured as far as it got.
    write!(count, "{value}").ok();
    count.0
}

/// Passes text through with line breaks turned into spaces, so a value
/// stays on its `key=value` line.
pub(crate) struct OneLine<'w, W: Write>(pub(crate) &'w mut W);

impl<W: Write> Write for OneLine<'_, W> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let mut rest = text;
        while let Some(at) = rest.find(['\n', '\r']) {
            self.0.write_str(&rest[..at])?;
            self.0.write_char(' ')?;
            rest = &rest[at + 1..];
        }
        self.0.write_str(rest)
    }
}

/// Drops the first `skip` bytes written to it, then passes the rest on,
/// starting at a character boundary.
struct Skip<'w, W: Write> {
    skip: usize,
    inner: &'w mut W,
}

impl<W: Write> Write for Skip<'_, W> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if self.skip >= text.len() {
            self.skip -= text.len();
            return Ok(());
        }
        let mut start = self.skip;
        self.skip = 0;
        while !text.is_char_boundary(start) {
            start += 1;
        }
        self.inner.write_str(&text[start..])
    }
}

/// Writes the newest of `parts` (oldest first in the iterator) that fit in
/// `cap` bytes, joined by `separator`: the newest is what the crash is
/// about. One part bigger than `cap` is written as its last `cap` bytes.
/// Each part is formatted twice, once to measure it, so nothing is kept.
pub(crate) fn newest_within<I, T>(parts: I, separator: &str, cap: usize, out: &mut impl Write)
where
    I: DoubleEndedIterator<Item = T> + Clone,
    T: Display,
{
    let mut kept = 0_usize;
    let mut bytes = 0_usize;
    for part in parts.clone().rev() {
        let more = measured(&part) + if kept == 0 { 0 } else { separator.len() };
        if bytes + more > cap {
            break;
        }
        bytes += more;
        kept += 1;
    }
    if kept == 0 {
        if let Some(last) = parts.clone().next_back() {
            let skip = measured(&last).saturating_sub(cap);
            let mut tail = Skip { skip, inner: out };
            write!(tail, "{last}").ok();
        }
        return;
    }
    let total = parts.clone().count();
    for (index, part) in parts.skip(total - kept).enumerate() {
        if index > 0 {
            // The writers here cut rather than fail; nothing to handle.
            out.write_str(separator).ok();
        }
        write!(out, "{part}").ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn a_fixed_writer_cuts_at_its_capacity_and_never_grows() -> Result<()> {
        let mut buffer = Vec::with_capacity(8);
        let before = buffer.capacity();
        let mut out = Fixed::new(&mut buffer);
        write!(out, "héllo, world")?;
        let text = String::from_utf8(out.bytes().to_vec())?;
        assert_eq!(text, "héllo, ", "cut on a character boundary");
        assert_eq!(buffer.capacity(), before, "the buffer did not grow");
        Ok(())
    }

    #[test]
    fn one_line_turns_breaks_into_spaces() -> Result<()> {
        let mut text = String::new();
        write!(OneLine(&mut text), "a\nb\r\nc")?;
        assert_eq!(text, "a b  c", "every break is a space");
        Ok(())
    }

    #[test]
    fn the_newest_parts_that_fit_are_kept_whole() -> Result<()> {
        let lines: Vec<String> = (0..200)
            .map(|i| format!("{i:04} {}", "x".repeat(1019)))
            .collect();
        let cap = 32 * 1024;
        let mut text = String::new();
        newest_within(lines.iter(), "\n", cap, &mut text);
        assert!(text.len() <= cap, "{} bytes is over the cap", text.len());
        assert!(text.ends_with(lines[199].as_str()), "the newest is kept");
        assert!(text.starts_with('0'), "whole lines only: {}", &text[..8]);

        let mut small = String::new();
        newest_within(lines[..2].iter(), "\n", cap, &mut small);
        assert_eq!(small, format!("{}\n{}", lines[0], lines[1]), "all of it");

        let huge = ["é".repeat(cap)];
        let mut one = String::new();
        newest_within(huge.iter(), "\n", cap, &mut one);
        assert!(one.len() <= cap, "one huge part is cut to the cap");
        assert!(one.ends_with('é'), "its end, on a boundary");

        let mut none = String::new();
        newest_within(std::iter::empty::<&str>(), "\n", cap, &mut none);
        assert!(none.is_empty(), "nothing to write");
        Ok(())
    }
}

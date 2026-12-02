// ============================================================================
// Module:       strobe_output::receive
// Description:  What a Spout or NDI receiver hands back: one picture's size
//               and byte order, in the caller's reused buffer.
//
// Dependencies: std
// ============================================================================

//! The shape of a received picture (D575).
//!
//! A receiver writes into a buffer the caller owns and reuses, so steady
//! state allocates nothing; what comes back is only what the caller needs to
//! read it. Rows are always top first and tightly packed, four bytes a pixel.

/// The order of a received pixel's four bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// R G B A.
    Rgba,
    /// B G R A: NDI's own order.
    Bgra,
}

/// One received picture, in the caller's buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Received {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The byte order.
    pub order: Order,
}

impl Received {
    /// The bytes the picture takes in the buffer.
    pub fn len(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }

    /// Whether it has no pixels.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Why a received picture could not be copied out.
#[cfg(any(feature = "ndi", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopyError {
    /// The source said 0 pixels wide or high.
    Empty,
    /// A row was missing or shorter than the width needs.
    Short,
}

/// Copies a `width` x `height` picture out of a source's rows into the
/// caller's `pixels`, tightly packed, top row first. `row_at` gives row
/// `index` of the source, whose rows may be padded past `width * 4` bytes.
///
/// `opaque` is for the layouts whose fourth byte is not alpha (NDI's
/// RGBX and BGRX): it is unspecified there, so every pixel is made opaque
/// rather than risk a picture that reads transparent.
///
/// A picture with no pixels is refused: a zero-sized row is not a chunk
/// size, and a release build aborts on that panic.
#[cfg(any(feature = "ndi", test))]
pub(crate) fn copy_rows<'a>(
    width: u32,
    height: u32,
    opaque: bool,
    row_at: impl Fn(usize) -> Option<&'a [u8]>,
    pixels: &mut Vec<u8>,
) -> Result<(), CopyError> {
    let row = width as usize * 4;
    if row == 0 || height == 0 {
        return Err(CopyError::Empty);
    }
    pixels.resize(row * height as usize, 0);
    for (index, out) in pixels.chunks_exact_mut(row).enumerate() {
        let line = row_at(index)
            .and_then(|line| line.get(..row))
            .ok_or(CopyError::Short)?;
        out.copy_from_slice(line);
        if opaque {
            for texel in out.as_chunks_mut::<4>().0 {
                texel[3] = 255;
            }
        }
    }
    Ok(())
}

/// Makes the caller's `pixels` exactly a `width` x `height` RGBA picture
/// long, and says whether it had to change. A receiver that hands a raw
/// pointer to a library calls this on every read: a buffer of any other
/// length is cleared to black first, so a library that writes nothing for a
/// read with no new frame never shows another picture's bytes.
#[cfg(any(windows, test))]
pub(crate) fn fit_buffer(pixels: &mut Vec<u8>, width: u32, height: u32) -> bool {
    let needed = width as usize * height as usize * 4;
    if pixels.len() == needed {
        return false;
    }
    pixels.clear();
    pixels.resize(needed, 0);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buffer_of_any_other_length_is_made_exact_and_black() {
        let mut pixels = vec![9; 8];
        assert!(!fit_buffer(&mut pixels, 2, 1), "8 bytes is 2x1 already");
        assert_eq!(pixels, [9; 8], "and is left as it is");
        assert!(fit_buffer(&mut pixels, 1, 1), "4 bytes is not 8");
        assert_eq!(pixels, [0; 4], "the old bytes are cleared, not kept");
        let mut empty = Vec::new();
        assert!(fit_buffer(&mut empty, 3, 2), "an empty spare is grown");
        assert_eq!(empty.len(), 24, "to the whole picture");
    }

    #[test]
    fn padded_rows_are_packed_tight() {
        // Two 1-pixel rows, each padded to 8 bytes by the source.
        let source = [[1, 2, 3, 4, 9, 9, 9, 9], [5, 6, 7, 8, 9, 9, 9, 9]];
        let mut pixels = vec![7; 3];
        let copied = copy_rows(
            1,
            2,
            false,
            |i| source.get(i).map(|r| r.as_slice()),
            &mut pixels,
        );
        assert_eq!(copied, Ok(()), "two rows copy");
        assert_eq!(pixels, [1, 2, 3, 4, 5, 6, 7, 8], "no padding, top first");
    }

    #[test]
    fn an_x_layout_is_made_opaque_and_an_alpha_one_is_kept() {
        let source = [[10, 20, 30, 0, 40, 50, 60, 128]];
        let mut pixels = Vec::new();
        assert_eq!(
            copy_rows(
                2,
                1,
                true,
                |i| source.get(i).map(|r| r.as_slice()),
                &mut pixels
            ),
            Ok(()),
            "RGBX copies"
        );
        assert_eq!(pixels, [10, 20, 30, 255, 40, 50, 60, 255], "alpha forced");
        assert_eq!(
            copy_rows(
                2,
                1,
                false,
                |i| source.get(i).map(|r| r.as_slice()),
                &mut pixels
            ),
            Ok(()),
            "RGBA copies"
        );
        assert_eq!(pixels, [10, 20, 30, 0, 40, 50, 60, 128], "alpha kept");
    }

    #[test]
    fn no_pixels_or_a_short_row_is_refused_not_a_panic() {
        let short = [[0_u8; 3]];
        let mut pixels = Vec::new();
        for (width, height) in [(0, 0), (0, 3), (3, 0)] {
            assert_eq!(
                copy_rows(width, height, false, |_| None, &mut pixels),
                Err(CopyError::Empty),
                "{width}x{height}"
            );
        }
        assert_eq!(
            copy_rows(
                1,
                1,
                false,
                |i| short.get(i).map(|r| r.as_slice()),
                &mut pixels
            ),
            Err(CopyError::Short),
            "3 bytes is not a pixel"
        );
        assert_eq!(
            copy_rows(
                1,
                2,
                false,
                |i| short.get(i).map(|r| r.as_slice()),
                &mut pixels
            ),
            Err(CopyError::Short),
            "a missing row"
        );
    }
}
